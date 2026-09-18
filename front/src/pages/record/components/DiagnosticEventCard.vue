<template>
  <article
    :data-diagnostic-event-sequence="event.sequence"
    class="rounded-lg border border-gray-200 bg-white p-4"
    :class="problem ? 'border-l-2 border-l-red-500' : ''"
  >
    <div class="flex flex-wrap items-start justify-between gap-2">
      <div class="min-w-0">
        <div class="flex flex-wrap items-center gap-2">
          <span class="font-mono text-[11px] font-semibold text-gray-400">
            #{{ event.sequence }}
          </span>
          <h4 class="text-sm font-semibold text-gray-900">
            {{ t(`recordPage.diagnostics.kinds.${event.kind}`) }}
          </h4>
        </div>
        <p class="mt-1 text-xs text-gray-500">
          {{ t(`recordPage.diagnostics.enum.${event.scope}`) }}
          <span aria-hidden="true"> · </span>
          {{ t(`recordPage.diagnostics.enum.${event.stage}`) }}
        </p>
      </div>
      <Badge :variant="problem ? 'destructive' : 'outline'" class="font-mono">
        +{{ formatMilliseconds(event.occurred_after_ms) }}
      </Badge>
    </div>

    <dl
      v-if="fields.length"
      class="mt-3 grid gap-x-5 gap-y-3 border-t border-gray-100 pt-3 sm:grid-cols-2"
    >
      <div v-for="detailField in fields" :key="detailField.label" class="min-w-0">
        <dt class="text-[11px] font-medium text-gray-500">
          {{ t(`recordPage.diagnostics.fields.${detailField.label}`) }}
        </dt>
        <dd
          class="mt-0.5 break-words text-sm text-gray-900"
          :class="detailField.mono ? 'font-mono text-xs leading-5' : ''"
        >
          {{ fieldValue(detailField) }}
        </dd>
      </div>
    </dl>

    <p class="mt-3 border-t border-gray-100 pt-3 text-xs leading-5 text-gray-500">
      <span class="font-medium text-gray-600">
        {{ t("recordPage.diagnostics.backendSummary") }}:
      </span>
      {{ event.summary }}
      <span v-if="event.summary_truncated" class="ml-1 text-amber-700">
        {{
          t("recordPage.diagnostics.summaryTruncated", {
            bytes: event.summary_original_bytes,
          })
        }}
      </span>
    </p>
  </article>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import type { RequestDiagnosticEvent } from "@/services/types";
import { formatMilliseconds } from "../composables/recordFormat";
import {
  diagnosticFields,
  diagnosticKindIsProblem,
  type DiagnosticFieldPresentation,
} from "../composables/diagnosticPresentation";

const props = defineProps<{
  event: RequestDiagnosticEvent;
}>();

const { t } = useI18n();
const fields = computed(() => diagnosticFields(props.event));
const problem = computed(() =>
  diagnosticKindIsProblem(
    props.event.kind,
    props.event.kind === "BILLING_DECISION" ? props.event.detail.reason : null,
  ),
);

const fieldValue = (detailField: DiagnosticFieldPresentation) => {
  if (detailField.value == null || detailField.value === "") {
    return t("recordPage.value.unavailable");
  }
  if (typeof detailField.value === "boolean") {
    return t(
      detailField.value
        ? "recordPage.diagnostics.boolean.yes"
        : "recordPage.diagnostics.boolean.no",
    );
  }
  if (detailField.enumValue) {
    return t(`recordPage.diagnostics.enum.${detailField.value}`);
  }
  if (detailField.enumValues && Array.isArray(detailField.value)) {
    return detailField.value.map((value) => t(`recordPage.diagnostics.enum.${value}`)).join(", ");
  }
  return String(detailField.value);
};
</script>
