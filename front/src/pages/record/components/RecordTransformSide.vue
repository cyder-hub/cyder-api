<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Pagination, PaginationContent, PaginationEllipsis, PaginationFirst, PaginationItem, PaginationLast, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
import type { RequestTransformStatus, TransformDiagnosticEvent, TransformDiagnosticSide } from "@/services/types";

const props = defineProps<{ title: string; status: RequestTransformStatus; side: TransformDiagnosticSide }>();
const { t, te, locale } = useI18n();
const page = ref(1);
const pageSize = 25;
const visibleEvents = computed(() => props.side.events.slice((page.value - 1) * pageSize, page.value * pageSize));
watch(() => props.side, () => { page.value = 1; });
const enumLabel = (value: string) => te(`recordPage.diagnostics.enum.${value}`) ? t(`recordPage.diagnostics.enum.${value}`) : t("common.notAvailable");
const integer = (value: string | number) => {
  try { return new Intl.NumberFormat(locale.value).format(BigInt(value)); }
  catch { return t("common.notAvailable"); }
};
const parameters = (event: TransformDiagnosticEvent) => {
  const keys = ["source_protocol", "target_protocol", "default_max_tokens", "input_count", "output_count", "observed_bytes"] as const;
  return keys.flatMap(key => {
    const value = event.parameters[key];
    if (value === undefined) return [];
    return [{ key, value: key === "source_protocol" || key === "target_protocol" ? enumLabel(String(value)) : integer(value) }];
  });
};
const statusLabel = computed(() => te(`recordDiagnosticLabels.statuses.${props.status}`) ? t(`recordDiagnosticLabels.statuses.${props.status}`) : t("common.notAvailable"));
</script>

<template>
  <section
    class="flex min-w-0 flex-col gap-3 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5"
    data-transform-side
    :data-transform-status="status"
    :data-diagnostic-availability="side.availability"
  >
    <div class="flex flex-wrap items-center justify-between gap-2 border-b border-gray-100 pb-3">
      <h3 class="text-sm font-semibold text-gray-900">{{ title }}</h3>
      <div class="flex flex-wrap items-center gap-1.5">
        <Badge variant="secondary" class="rounded-full text-[11px]">{{ statusLabel }}</Badge>
        <Badge variant="outline" class="rounded-full text-[11px]">{{ t(`recordDiagnosticLabels.availability.${side.availability}`) }}</Badge>
      </div>
    </div>

    <p v-if="side.availability !== 'COMPLETE'" class="text-xs text-gray-500">{{ t(`recordDiagnosticLabels.availabilityHelp.${side.availability}`) }}</p>
    <p v-if="side.unavailable_reason" class="text-xs text-gray-500" data-diagnostic-reason>{{ t(`recordDiagnosticLabels.reasons.${side.unavailable_reason}`) }}</p>
    <p v-if="side.availability === 'COMPLETE' && side.events.length === 0" class="text-xs text-gray-500" data-no-transform-events>{{ t('recordDiagnosticLabels.noEvents') }}</p>

    <ol v-if="side.events.length" class="flex flex-col gap-2" data-transform-events>
      <li
        v-for="(event, index) in visibleEvents"
        :key="`${page}:${index}`"
        class="flex min-w-0 flex-col gap-2 rounded-lg border border-gray-200/70 bg-gray-50/50 p-3"
        data-transform-event
      >
        <div class="flex flex-wrap items-center gap-2 text-xs">
          <span class="font-medium text-gray-500">{{ enumLabel(event.phase) }}</span>
          <Badge variant="outline" class="h-5 rounded-full border-gray-200 bg-white px-2 text-[10px]">{{ t(`recordDiagnosticLabels.actions.${event.action}`) }}</Badge>
          <span class="text-gray-700">{{ t(`recordDiagnosticLabels.impacts.${event.impact}`) }}</span>
          <span class="ml-auto font-mono text-[11px] text-gray-400 tabular-nums">{{ t('recordDiagnosticLabels.occurrences', { count: integer(event.occurrence_count) }) }}</span>
        </div>
        <p class="break-words text-xs font-medium text-gray-900">{{ enumLabel(event.reason_code) }}</p>
        <p v-if="event.reason_code === 'SYNTHETIC_ANTHROPIC_MAX_TOKENS'" class="text-xs text-gray-500" data-transform-default-explanation>
          {{ event.parameters.default_max_tokens === undefined ? t('recordDiagnosticLabels.defaultMaxTokensMissing') : t('recordDiagnosticLabels.defaultMaxTokens', { value: integer(event.parameters.default_max_tokens) }) }}
        </p>
        <dl class="flex flex-wrap gap-x-5 gap-y-1.5 border-t border-gray-200/60 pt-2 text-xs">
          <div>
            <dt class="text-[11px] text-gray-400">{{ t('recordDiagnosticLabels.semanticObject') }}</dt>
            <dd class="text-gray-800">{{ enumLabel(event.semantic_object) }}</dd>
          </div>
          <div v-for="parameter in parameters(event)" :key="parameter.key">
            <dt class="text-[11px] text-gray-400">{{ t(`recordDiagnosticLabels.parameters.${parameter.key}`) }}</dt>
            <dd class="font-mono text-gray-800 tabular-nums">{{ parameter.value }}</dd>
          </div>
        </dl>
      </li>
    </ol>

    <div v-if="side.events.length > pageSize" class="flex flex-col gap-2 border-t border-gray-100 pt-3 sm:flex-row sm:items-center sm:justify-between">
      <span class="text-xs text-gray-500">{{ t('recordDiagnosticLabels.eventCount', { count: integer(side.events.length) }) }}</span>
      <Pagination v-slot="{ page: current }" v-model:page="page" :total="side.events.length" :items-per-page="pageSize" :sibling-count="1" show-edges class="mx-0 w-auto">
        <PaginationContent v-slot="{ items }"><PaginationFirst /><PaginationPrevious /><template v-for="(item, index) in items" :key="index"><PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">{{ item.value }}</PaginationItem><PaginationEllipsis v-else :index="index" /></template><PaginationNext /><PaginationLast /></PaginationContent>
      </Pagination>
    </div>
  </section>
</template>
