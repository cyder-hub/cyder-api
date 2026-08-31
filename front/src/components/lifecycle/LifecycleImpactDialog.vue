<script setup lang="ts">
import { computed, type DeepReadonly } from "vue";
import { AlertTriangle, Loader2, RefreshCcw } from "lucide-vue-next";
import { RouterLink } from "vue-router";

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
import type { LifecycleMutationPhase } from "@/composables/useLifecycleMutation";
import type {
  LifecyclePreviewData,
  ManagerRuntimeSyncResource,
} from "@/services/types";

const props = withDefaults(
  defineProps<{
    open: boolean;
    title: string;
    description: string;
    confirmLabel: string;
    preview: DeepReadonly<LifecyclePreviewData> | null;
    phase: LifecycleMutationPhase;
    error: DeepReadonly<LifecycleClientError> | null;
    committedRuntimeFailure: DeepReadonly<ManagerRuntimeSyncResource> | null;
    refreshError: string | null;
    danger?: boolean;
  }>(),
  { danger: false },
);

const emit = defineEmits<{
  "update:open": [open: boolean];
  confirm: [];
  cancel: [];
  repreview: [];
}>();

const projection = computed(() => props.preview?.projection ?? null);
const publicNameImpact = computed(
  () => projection.value?.public_name_impact ?? null,
);
const enabledAclCount = computed(
  () => projection.value?.acl_rules.filter((rule) => rule.is_enabled).length ?? 0,
);
const dependentCounts = computed(() => {
  const counts = new Map<string, number>();
  for (const dependent of projection.value?.dependents ?? []) {
    counts.set(dependent.kind, (counts.get(dependent.kind) ?? 0) + 1);
  }
  return [...counts.entries()].sort(([left], [right]) => left.localeCompare(right));
});
const providerById = computed(
  () => new Map((projection.value?.providers ?? []).map((provider) => [provider.id, provider])),
);

function handleOpenChange(open: boolean): void {
  if (open) {
    emit("update:open", true);
    return;
  }
  emit("cancel");
}
</script>

<template>
  <Dialog :open="open" @update:open="handleOpenChange">
    <DialogContent
      class="overflow-hidden border-gray-200 bg-white p-0 sm:max-w-3xl sm:gap-0 sm:p-0"
      :show-close-button="phase !== 'APPLYING'"
    >
      <DialogHeader class="border-b border-gray-100 px-4 py-4 sm:px-6">
        <DialogTitle class="text-base font-semibold text-gray-900">
          {{ title }}
        </DialogTitle>
        <DialogDescription class="mt-1 text-sm leading-5 text-gray-500">
          {{ description }}
        </DialogDescription>
      </DialogHeader>

      <div class="min-h-0 flex-1 overflow-y-auto px-4 py-4 sm:max-h-[62dvh] sm:px-6">
        <div
          v-if="phase === 'PREVIEWING'"
          class="flex items-center justify-center py-14 text-sm text-gray-500"
        >
          <Loader2 class="mr-2 h-5 w-5 animate-spin" />
          {{ $t("lifecycle.previewLoading") }}
        </div>

        <div
          v-else-if="phase === 'STALE'"
          class="rounded-lg border border-amber-200 bg-amber-50 p-4 text-sm text-amber-900"
        >
          <div class="flex gap-3">
            <AlertTriangle class="mt-0.5 h-4 w-4 shrink-0" />
            <div>
              <p class="font-medium">{{ $t("lifecycle.staleTitle") }}</p>
              <p class="mt-1 leading-5 text-amber-800">
                {{ $t("lifecycle.staleDescription") }}
              </p>
            </div>
          </div>
        </div>

        <div
          v-else-if="phase === 'COMMITTED'"
          class="rounded-lg border border-amber-200 bg-amber-50 p-4 text-sm text-amber-900"
        >
          <div class="flex gap-3">
            <AlertTriangle class="mt-0.5 h-4 w-4 shrink-0" />
            <div class="min-w-0">
              <p class="font-medium">{{ $t("lifecycle.committedTitle") }}</p>
              <p class="mt-1 leading-5 text-amber-800">
                {{ $t("lifecycle.committedDescription") }}
              </p>
              <p
                v-if="committedRuntimeFailure?.type === 'LIFECYCLE'"
                class="mt-2 break-all font-mono text-xs text-amber-800"
              >
                {{ committedRuntimeFailure.receipt.kind }} ·
                {{ committedRuntimeFailure.failures.map((failure) => failure.component).join(", ") }}
              </p>
              <p v-if="refreshError" class="mt-2 text-xs text-red-700">
                {{ $t("lifecycle.refreshFailed", { error: refreshError }) }}
              </p>
            </div>
          </div>
        </div>

        <div
          v-else-if="phase === 'APPLIED' && refreshError"
          class="rounded-lg border border-amber-200 bg-amber-50 p-4 text-sm text-amber-900"
        >
          <div class="flex gap-3">
            <AlertTriangle class="mt-0.5 h-4 w-4 shrink-0" />
            <div class="min-w-0">
              <p class="font-medium">{{ $t("lifecycle.appliedRefreshTitle") }}</p>
              <p class="mt-1 leading-5 text-amber-800">
                {{ $t("lifecycle.appliedRefreshDescription") }}
              </p>
              <p class="mt-2 break-words text-xs text-red-700">
                {{ $t("lifecycle.refreshFailed", { error: refreshError }) }}
              </p>
            </div>
          </div>
        </div>

        <div
          v-else-if="phase === 'FAILED'"
          class="rounded-lg border border-red-200 bg-red-50 p-4 text-sm text-red-700"
        >
          <p class="font-medium">{{ $t("lifecycle.previewFailed") }}</p>
          <p class="mt-1 break-words leading-5">{{ error?.message }}</p>
        </div>

        <div v-else-if="projection" class="space-y-5">
          <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <div class="sm:col-span-2">
              <p class="text-xs font-medium uppercase tracking-wider text-gray-500">
                {{ $t("lifecycle.operationLabel") }}
              </p>
              <p class="mt-1 font-mono text-sm text-gray-900">
                {{ $t(`lifecycle.operation.${projection.operation}`) }}
              </p>
            </div>
            <div>
              <p class="text-xs font-medium uppercase tracking-wider text-gray-500">
                {{ $t("lifecycle.rootLabel") }}
              </p>
              <p class="mt-1 font-mono text-sm text-gray-900">
                {{ projection.root.kind }} #{{ projection.root.id }}
              </p>
            </div>
          </div>

          <div
            v-if="projection.target_transition"
            class="border-y border-gray-100 py-4"
          >
            <p class="text-xs font-medium uppercase tracking-wider text-gray-500">
              {{ $t("lifecycle.targetTransition") }}
            </p>
            <div class="mt-3 grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
              <div>
                <p class="text-xs text-gray-500">{{ $t("lifecycle.currentTarget") }}</p>
                <p class="mt-1 font-mono text-gray-900">
                  #{{ projection.target_transition.current_target_model_id }}
                </p>
              </div>
              <div>
                <p class="text-xs text-gray-500">{{ $t("lifecycle.requestedTarget") }}</p>
                <p class="mt-1 font-mono text-gray-900">
                  #{{ projection.target_transition.requested_target_model_id }}
                </p>
              </div>
            </div>
          </div>

          <div
            v-if="!preview?.requires_expanded_confirmation && !projection.target_transition"
            class="rounded-lg border border-gray-200 bg-gray-50 px-4 py-3 text-sm text-gray-600"
          >
            {{ $t("lifecycle.lightConfirmation") }}
          </div>

          <template v-if="preview?.requires_expanded_confirmation || projection.target_transition">
            <section v-if="projection.physical_models.length" class="space-y-2">
              <h3 class="text-sm font-semibold text-gray-900">
                {{ $t("lifecycle.sections.models", { count: projection.physical_models.length }) }}
              </h3>
              <div class="divide-y divide-gray-100 border-y border-gray-100">
                <div
                  v-for="model in projection.physical_models"
                  :key="model.id"
                  class="flex flex-col gap-2 py-3 text-sm sm:flex-row sm:items-start sm:justify-between sm:gap-3"
                >
                  <div class="min-w-0">
                    <p class="break-all font-mono text-gray-900 sm:truncate">{{ model.model_name }}</p>
                    <p class="mt-1 text-xs text-gray-500">
                      {{ model.model_kind }} · Provider #{{ model.provider_id }} · Model #{{ model.id }}
                    </p>
                  </div>
                  <div class="flex w-full shrink-0 flex-wrap justify-start gap-1 sm:w-auto sm:justify-end">
                    <Badge variant="outline" class="font-mono text-[11px]">
                      {{ model.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
                    </Badge>
                    <Badge variant="outline" class="font-mono text-[11px]">
                      {{ providerById.get(model.provider_id)?.is_enabled ? $t("lifecycle.providerOpen") : $t("lifecycle.providerClosed") }}
                    </Badge>
                    <Badge variant="outline" class="font-mono text-[11px]">
                      {{ model.is_direct_access_enabled ? $t("lifecycle.directOpen") : $t("lifecycle.directClosed") }}
                    </Badge>
                  </div>
                </div>
              </div>
            </section>

            <section v-if="projection.logical_models.length" class="space-y-2">
              <h3 class="text-sm font-semibold text-gray-900">
                {{ $t("lifecycle.sections.logicalModels", { count: projection.logical_models.length }) }}
              </h3>
              <div class="divide-y divide-gray-100 border-y border-gray-100">
                <div
                  v-for="logical in projection.logical_models"
                  :key="logical.id"
                  class="flex items-start justify-between gap-3 py-3 text-sm"
                >
                  <div class="min-w-0">
                    <p class="truncate font-mono text-gray-900">{{ logical.name }}</p>
                    <p class="mt-1 text-xs text-gray-500">
                      #{{ logical.id }} · {{ logical.model_kind }} · Target #{{ logical.target_model_id }}
                    </p>
                  </div>
                  <Badge variant="outline" class="shrink-0 font-mono text-[11px]">
                    v{{ logical.revision }}
                  </Badge>
                </div>
              </div>
            </section>

            <section v-if="projection.acl_rules.length || projection.api_keys.length" class="space-y-2">
              <h3 class="text-sm font-semibold text-gray-900">
                {{ $t("lifecycle.sections.acl") }}
              </h3>
              <p class="text-sm text-gray-600">
                {{ $t("lifecycle.aclSummary", {
                  total: projection.acl_rules.length,
                  enabled: enabledAclCount,
                  keys: projection.api_keys.length,
                }) }}
              </p>
              <div v-if="projection.api_keys.length" class="flex flex-wrap gap-2">
                <RouterLink
                  v-for="apiKey in projection.api_keys"
                  :key="apiKey.id"
                  :to="{ path: '/api_key', query: { api_key_id: String(apiKey.id) } }"
                  class="rounded-md border border-gray-200 px-2.5 py-1.5 text-xs text-gray-700 hover:border-gray-400 hover:text-gray-900"
                >
                  {{ apiKey.name }} · #{{ apiKey.id }}
                </RouterLink>
              </div>
            </section>

            <section
              v-if="publicNameImpact && (publicNameImpact.added_entries.length || publicNameImpact.removed_entries.length || publicNameImpact.retained_entries.length)"
              class="space-y-2"
            >
              <h3 class="text-sm font-semibold text-gray-900">
                {{ $t("lifecycle.sections.publicNames") }}
              </h3>
              <div class="flex flex-wrap gap-2">
                <Badge
                  v-for="entry in [...publicNameImpact.added_entries, ...publicNameImpact.removed_entries, ...publicNameImpact.retained_entries]"
                  :key="`${entry.public_name}-${entry.logical_model_id}`"
                  variant="outline"
                  class="font-mono text-[11px]"
                >
                  {{ entry.public_name }}
                </Badge>
              </div>
            </section>

            <section v-if="dependentCounts.length" class="space-y-2">
              <h3 class="text-sm font-semibold text-gray-900">
                {{ $t("lifecycle.sections.dependents") }}
              </h3>
              <dl class="divide-y divide-gray-100 border-y border-gray-100 text-sm">
                <div
                  v-for="[kind, count] in dependentCounts"
                  :key="kind"
                  class="flex items-center justify-between gap-4 py-2.5"
                >
                  <dt class="font-mono text-xs text-gray-600">{{ kind }}</dt>
                  <dd class="font-mono text-xs text-gray-900">{{ count }}</dd>
                </div>
              </dl>
            </section>
          </template>
        </div>
      </div>

      <DialogFooter class="border-t border-gray-100 px-4 py-4 sm:px-6">
        <Button
          v-if="phase === 'STALE' || phase === 'FAILED'"
          variant="outline"
          class="w-full sm:w-auto"
          @click="$emit('repreview')"
        >
          <RefreshCcw class="mr-1.5 h-4 w-4" />
          {{ $t("lifecycle.repreview") }}
        </Button>
        <Button
          variant="ghost"
          class="w-full text-gray-600 sm:w-auto"
          :disabled="phase === 'APPLYING'"
          @click="$emit('cancel')"
        >
          {{ phase === "COMMITTED" || phase === "APPLIED" ? $t("common.close") : $t("common.cancel") }}
        </Button>
        <Button
          v-if="phase !== 'COMMITTED' && phase !== 'APPLIED'"
          :variant="danger ? 'destructive' : 'default'"
          class="w-full sm:w-auto"
          :disabled="phase !== 'READY'"
          @click="$emit('confirm')"
        >
          <Loader2 v-if="phase === 'APPLYING'" class="mr-1.5 h-4 w-4 animate-spin" />
          {{ confirmLabel }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
