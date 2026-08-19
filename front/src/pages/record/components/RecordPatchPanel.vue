<template>
  <div class="px-4 py-5 sm:px-6 sm:py-6">
    <div>
      <h3 class="text-sm font-semibold text-gray-900">
        {{ t("recordPage.diagnostics.patch.title") }}
      </h3>
      <p class="mt-1 max-w-2xl text-xs leading-5 text-gray-500">
        {{ t("recordPage.diagnostics.patch.description") }}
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

      <div
        v-if="patchEvents.length === 0"
        class="mt-4 rounded-lg border border-dashed border-gray-200 bg-gray-50 px-4 py-12 text-center"
      >
        <FileCheck2 class="mx-auto h-7 w-7 text-gray-400" />
        <p class="mt-3 text-sm font-medium text-gray-700">
          {{ t("recordPage.diagnostics.patch.emptyTitle") }}
        </p>
        <p class="mt-1 text-xs leading-5 text-gray-500">
          {{ t("recordPage.diagnostics.patch.emptyDescription") }}
        </p>
      </div>

      <div v-else class="mt-5 space-y-7">
        <section
          v-for="section in populatedSections"
          :key="section.key"
          :aria-labelledby="`patch-section-${section.key}`"
        >
          <div class="flex items-center justify-between gap-3">
            <h4
              :id="`patch-section-${section.key}`"
              class="text-xs font-semibold uppercase tracking-wide text-gray-500"
            >
              {{ t(`recordPage.diagnostics.patch.sections.${section.key}`) }}
            </h4>
            <Badge variant="outline" class="font-mono">{{ section.events.length }}</Badge>
          </div>
          <ol class="mt-3 space-y-3">
            <li v-for="event in section.events" :key="event.sequence">
              <DiagnosticEventCard :event="event" />
            </li>
          </ol>
        </section>
      </div>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import {
  CircleAlert,
  FileCheck2,
  Loader2,
  RotateCcw,
  TriangleAlert,
} from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type {
  DiagnosticEventKind,
  RequestDiagnosticEvent,
  RequestDiagnosticTimeline,
} from "@/services/types";
import {
  patchDiagnosticEvents,
  patchEventsByKind,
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
const patchEvents = computed(() =>
  props.diagnostics ? patchDiagnosticEvents(props.diagnostics.events) : [],
);

interface PatchSection {
  key: string;
  kinds: readonly DiagnosticEventKind[];
}

const sections: PatchSection[] = [
  { key: "evaluation", kinds: ["PATCH_EVALUATED"] },
  { key: "layers", kinds: ["PATCH_LAYER"] },
  { key: "applied", kinds: ["PATCH_RULE_APPLIED"] },
  { key: "overridden", kinds: ["PATCH_RULE_OVERRIDDEN"] },
  { key: "conflicts", kinds: ["PATCH_CONFLICT"] },
  { key: "truncation", kinds: ["COLLECTION_TRUNCATED"] },
];

const populatedSections = computed(() =>
  sections
    .map((section) => ({
      key: section.key,
      events: patchEventsByKind(patchEvents.value, section.kinds),
    }))
    .filter(
      (section): section is { key: string; events: RequestDiagnosticEvent[] } =>
        section.events.length > 0,
    ),
);
</script>
