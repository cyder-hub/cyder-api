<script setup lang="ts">
import { computed, type DeepReadonly } from "vue";
import { AlertTriangle, Loader2, RefreshCcw } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { LifecycleClientError } from "@/composables/lifecycleErrors";
import {
  publicNameDiagnosticIdentity,
  summarizePublicNameImpact,
  type PublicNameMutationClass,
} from "@/composables/publicNameImpactViewModel";
import type { LifecycleMutationPhase } from "@/composables/useLifecycleMutation";
import type {
  LogicalPublicNameMutationPreview,
  ManagerRuntimeSyncResource,
} from "@/services/types";

const props = defineProps<{
  open: boolean;
  title: string;
  description: string;
  confirmLabel: string;
  preview: DeepReadonly<LogicalPublicNameMutationPreview> | null;
  phase: LifecycleMutationPhase;
  error: DeepReadonly<LifecycleClientError> | null;
  committedRuntimeFailure: DeepReadonly<ManagerRuntimeSyncResource> | null;
  refreshError: string | null;
  classification?: PublicNameMutationClass;
}>();

const emit = defineEmits<{
  confirm: [];
  cancel: [];
  repreview: [];
}>();

const impact = computed(() => props.preview?.impact ?? null);
const summary = computed(() =>
  impact.value ? summarizePublicNameImpact(impact.value) : null,
);
const effectiveClassification = computed(
  () => props.classification ?? summary.value?.classification ?? "FAMILY_UNCHANGED",
);
</script>

<template>
  <Dialog :open="open" @update:open="(value) => !value && emit('cancel')">
    <DialogContent
      class="flex max-h-[92dvh] flex-col overflow-hidden border-gray-200 bg-white p-0 sm:max-w-3xl sm:gap-0 sm:p-0"
      :show-close-button="phase !== 'APPLYING'"
    >
      <DialogHeader class="border-b border-gray-100 px-4 py-4 text-left sm:px-6">
        <DialogTitle class="text-base font-semibold text-gray-900">{{ title }}</DialogTitle>
        <DialogDescription class="mt-1 text-sm leading-5 text-gray-500">
          {{ description }}
        </DialogDescription>
      </DialogHeader>

      <div class="min-h-0 flex-1 overflow-y-auto px-4 py-4 sm:px-6">
        <div v-if="phase === 'PREVIEWING'" class="flex items-center justify-center py-14 text-sm text-gray-500">
          <Loader2 class="mr-2 h-5 w-5 animate-spin" />
          {{ $t("publicNameImpact.previewLoading") }}
        </div>

        <div v-else-if="phase === 'STALE'" class="rounded-lg border border-amber-200 bg-amber-50 p-4 text-sm text-amber-900">
          <div class="flex gap-3">
            <AlertTriangle class="mt-0.5 h-4 w-4 shrink-0" />
            <div>
              <p class="font-medium">{{ $t("publicNameImpact.staleTitle") }}</p>
              <p class="mt-1 leading-5">{{ $t("publicNameImpact.staleDescription") }}</p>
            </div>
          </div>
        </div>

        <div v-else-if="phase === 'COMMITTED'" class="rounded-lg border border-amber-200 bg-amber-50 p-4 text-sm text-amber-900">
          <div class="flex gap-3">
            <AlertTriangle class="mt-0.5 h-4 w-4 shrink-0" />
            <div class="min-w-0">
              <p class="font-medium">{{ $t("publicNameImpact.committedTitle") }}</p>
              <p class="mt-1 leading-5">{{ $t("publicNameImpact.committedDescription") }}</p>
              <p v-if="committedRuntimeFailure" class="mt-2 break-all font-mono text-xs">
                {{ committedRuntimeFailure.type }}
              </p>
              <p v-if="refreshError" class="mt-2 break-words text-xs text-red-700">{{ refreshError }}</p>
            </div>
          </div>
        </div>

        <div v-else-if="phase === 'APPLIED' && refreshError" class="rounded-lg border border-amber-200 bg-amber-50 p-4 text-sm text-amber-900">
          {{ $t("publicNameImpact.refreshFailed", { error: refreshError }) }}
        </div>

        <div v-else-if="phase === 'FAILED'" role="alert" class="rounded-lg border border-red-200 bg-red-50 p-4 text-sm text-red-700">
          <p class="font-medium">{{ $t("publicNameImpact.previewFailed") }}</p>
          <p class="mt-1 break-words leading-5">{{ error?.message }}</p>
        </div>

        <div v-else-if="impact && summary" class="space-y-5">
          <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
            <div class="min-w-0">
              <p class="text-xs font-medium uppercase tracking-wider text-gray-500">{{ $t("publicNameImpact.operation") }}</p>
              <p class="mt-1 break-all font-mono text-sm text-gray-900">{{ impact.operation }} · {{ impact.root.kind }} #{{ impact.root.id }}</p>
            </div>
            <Badge :variant="effectiveClassification === 'DESTRUCTIVE' ? 'destructive' : 'outline'" class="w-fit font-mono text-[11px]">
              {{ $t(`publicNameImpact.classification.${effectiveClassification}`) }}
            </Badge>
          </div>

          <div class="grid grid-cols-2 gap-3 sm:grid-cols-4">
            <div v-for="item in [
              ['added', summary.addedCount],
              ['removed', summary.removedCount],
              ['retained', summary.retainedCount],
              ['diagnostics', summary.diagnosticCount],
            ]" :key="String(item[0])" class="rounded-lg border border-gray-200 bg-gray-50 px-3 py-3">
              <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">{{ $t(`publicNameImpact.counts.${item[0]}`) }}</p>
              <p class="mt-1 font-mono text-lg text-gray-900">{{ item[1] }}</p>
            </div>
          </div>

          <section v-for="section in [
            { key: 'removed', entries: impact.removed_entries },
            { key: 'added', entries: impact.added_entries },
            { key: 'retained', entries: impact.retained_entries },
          ]" :key="section.key" v-show="section.entries.length" class="space-y-2">
            <h3 class="text-sm font-semibold text-gray-900">{{ $t(`publicNameImpact.sections.${section.key}`, { count: section.entries.length }) }}</h3>
            <div class="divide-y divide-gray-100 rounded-lg border border-gray-200">
              <div v-for="entry in section.entries" :key="`${section.key}-${entry.public_name}-${entry.logical_model_id}`" class="px-3.5 py-3 text-sm">
                <p class="break-all font-mono text-gray-900">{{ entry.public_name }}</p>
                <p class="mt-1 break-words text-xs text-gray-500">
                  {{ $t("publicNameImpact.owner", { base: entry.base_name, id: entry.logical_model_id }) }}
                  <template v-if="entry.suffix"> · {{ $t("publicNameImpact.suffix", { suffix: entry.suffix }) }}</template>
                </p>
                <p v-if="entry.provenance.length" class="mt-1 break-words font-mono text-[11px] text-gray-500">
                  {{ entry.provenance.map((item) => `Source #${item.source_id} / Variant #${item.variant_id}`).join(" · ") }}
                </p>
              </div>
            </div>
          </section>

          <section v-if="impact.diagnostics_after.length" class="space-y-2">
            <h3 class="text-sm font-semibold text-gray-900">{{ $t("publicNameImpact.sections.diagnostics", { count: impact.diagnostics_after.length }) }}</h3>
            <div class="divide-y divide-gray-100 rounded-lg border border-red-200 bg-red-50/50">
              <div v-for="diagnostic in impact.diagnostics_after" :key="publicNameDiagnosticIdentity(diagnostic)" class="px-3.5 py-3 text-sm">
                <p class="font-medium text-red-800">{{ $t(`publicNameImpact.diagnostic.${diagnostic.key.kind}`) }}</p>
                <p v-if="diagnostic.key.public_name" class="mt-1 break-all font-mono text-xs text-red-700">{{ diagnostic.key.public_name }}</p>
                <p class="mt-1 break-words font-mono text-[11px] text-red-700">
                  Logical {{ diagnostic.key.logical_model_ids.map((id) => `#${id}`).join(", ") || "-" }} ·
                  Source {{ diagnostic.key.source_ids.map((id) => `#${id}`).join(", ") || "-" }} ·
                  Variant {{ diagnostic.key.variant_ids.map((id) => `#${id}`).join(", ") || "-" }}
                </p>
              </div>
            </div>
          </section>
        </div>
      </div>

      <DialogFooter class="flex-col gap-2 border-t border-gray-100 px-4 py-4 sm:flex-row sm:justify-end sm:px-6">
        <Button v-if="phase === 'STALE' || phase === 'FAILED'" variant="outline" class="w-full sm:w-auto" @click="emit('repreview')">
          <RefreshCcw class="mr-1.5 h-4 w-4" />
          {{ $t("publicNameImpact.repreview") }}
        </Button>
        <Button variant="ghost" class="w-full text-gray-600 sm:w-auto" :disabled="phase === 'APPLYING'" @click="emit('cancel')">
          {{ phase === "COMMITTED" || phase === "APPLIED" ? $t("common.close") : $t("common.cancel") }}
        </Button>
        <Button v-if="phase !== 'COMMITTED' && phase !== 'APPLIED'" :variant="effectiveClassification === 'DESTRUCTIVE' ? 'destructive' : 'default'" class="w-full sm:w-auto" :disabled="phase !== 'READY'" @click="emit('confirm')">
          <Loader2 v-if="phase === 'APPLYING'" class="mr-1.5 h-4 w-4 animate-spin" />
          {{ confirmLabel }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
