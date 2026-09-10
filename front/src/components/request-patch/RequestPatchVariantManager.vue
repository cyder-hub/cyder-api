<template>
  <div class="flex h-full min-h-0 flex-col">
    <div class="flex flex-col gap-3 border-b border-gray-100 px-4 py-4 sm:flex-row sm:items-start sm:justify-between sm:px-6">
      <div class="min-w-0">
        <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">{{ t("requestPatchVariant.manager.eyebrow") }}</p>
        <h2 class="mt-1 truncate text-lg font-semibold text-gray-900">{{ props.title }}</h2>
        <p class="mt-1 text-sm leading-5 text-gray-500">{{ t("requestPatchVariant.manager.description") }}</p>
      </div>
      <div class="flex shrink-0 gap-2">
        <Button variant="ghost" size="sm" :disabled="isLoading || isRefreshing" @click="refresh">
          <RefreshCw class="mr-1.5 h-4 w-4" :class="{ 'animate-spin': isRefreshing }" />
          {{ t("requestPatchVariant.actions.refresh") }}
        </Button>
        <Button size="sm" :disabled="isLoading" @click="openCreate">
          <Plus class="mr-1.5 h-4 w-4" />
          {{ t("requestPatchVariant.actions.addVariant") }}
        </Button>
      </div>
    </div>

    <div class="min-h-0 flex-1 overflow-y-auto px-4 py-5 sm:px-6">
      <div v-if="isLoading" class="flex items-center justify-center py-16 text-sm text-gray-500">
        <Loader2 class="mr-2 h-5 w-5 animate-spin text-gray-400" />
        {{ t("requestPatchVariant.manager.loading") }}
      </div>

      <div v-else-if="loadError" class="rounded-lg border border-red-200 bg-red-50 px-4 py-5">
        <p class="text-sm leading-5 text-red-700">{{ loadError }}</p>
        <Button class="mt-3" variant="outline" size="sm" @click="refresh">{{ t("common.retry") }}</Button>
      </div>

      <div v-else class="space-y-5">
        <div class="grid gap-3 sm:grid-cols-3">
          <div class="rounded-lg border border-gray-200 bg-gray-50/60 px-3 py-3">
            <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">{{ t("requestPatchVariant.manager.totalVariants") }}</p>
            <p class="mt-1 font-mono text-lg text-gray-900">{{ variants.length }}</p>
          </div>
          <div class="rounded-lg border border-gray-200 bg-gray-50/60 px-3 py-3">
            <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">{{ t("requestPatchVariant.manager.totalRules") }}</p>
            <p class="mt-1 font-mono text-lg text-gray-900">{{ ruleCount }}</p>
          </div>
          <div class="rounded-lg border border-gray-200 bg-gray-50/60 px-3 py-3">
            <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">{{ t("requestPatchVariant.manager.suffixVariants") }}</p>
            <p class="mt-1 font-mono text-lg text-gray-900">{{ suffixVariants.length }}</p>
          </div>
        </div>

        <div v-if="variants.length === 0" class="rounded-lg border border-dashed border-gray-200 bg-gray-50/60 px-4 py-10 text-center">
          <p class="text-sm font-medium text-gray-600">{{ t("requestPatchVariant.manager.empty") }}</p>
          <p class="mt-1 text-xs leading-5 text-gray-500">{{ t("requestPatchVariant.manager.emptyDescription") }}</p>
          <Button class="mt-4" variant="outline" size="sm" @click="openCreate">
            <Plus class="mr-1.5 h-4 w-4" />
            {{ t("requestPatchVariant.actions.addVariant") }}
          </Button>
        </div>

        <template v-else>
          <div class="hidden overflow-hidden rounded-lg border border-gray-200 md:block">
            <Table>
              <TableHeader>
                <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
                  <TableHead class="text-xs font-medium uppercase tracking-wider text-gray-500">{{ t("requestPatchVariant.fields.variant") }}</TableHead>
                  <TableHead class="text-xs font-medium uppercase tracking-wider text-gray-500">{{ t("requestPatchVariant.fields.status") }}</TableHead>
                  <TableHead class="text-xs font-medium uppercase tracking-wider text-gray-500">{{ t("requestPatchVariant.fields.rules") }}</TableHead>
                  <TableHead class="text-xs font-medium uppercase tracking-wider text-gray-500">{{ t("requestPatchVariant.fields.expose") }}</TableHead>
                  <TableHead class="text-right text-xs font-medium uppercase tracking-wider text-gray-500">{{ t("common.actions") }}</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                <TableRow v-for="item in variants" :key="item.variant.id">
                  <TableCell>
                    <div class="flex flex-wrap items-center gap-1.5">
                      <Badge variant="outline" class="font-mono text-[10px]">{{ variantLabel(item) }}</Badge>
                      <span class="font-mono text-[11px] text-gray-500">#{{ item.variant.id }}</span>
                    </div>
                    <p v-if="isDisabledTombstone(item)" class="mt-1 text-xs text-gray-500">{{ t("requestPatchVariant.states.tombstone") }}</p>
                    <p v-else-if="isMetadataOnly(item)" class="mt-1 text-xs text-gray-500">{{ t("requestPatchVariant.states.metadataOverride") }}</p>
                  </TableCell>
                  <TableCell><Badge :variant="item.variant.is_enabled ? 'secondary' : 'outline'" class="font-mono text-[10px]">{{ item.variant.is_enabled ? t("requestPatchVariant.states.enabled") : t("requestPatchVariant.states.disabled") }}</Badge></TableCell>
                  <TableCell class="font-mono text-xs text-gray-700">{{ item.rules.length }}</TableCell>
                  <TableCell><Badge variant="outline" class="font-mono text-[10px]">{{ item.variant.expose_in_models ? t("common.yes") : t("common.no") }}</Badge></TableCell>
                  <TableCell class="text-right">
                    <div class="flex items-center justify-end gap-1">
                      <Button v-if="isDisabledTombstone(item)" variant="outline" size="sm" :disabled="isBusy(item.variant.id)" @click="restoreVariant(item)">{{ t("requestPatchVariant.actions.restore") }}</Button>
                      <Button v-else variant="ghost" size="icon-sm" class="text-gray-600" :aria-label="t('requestPatchVariant.actions.editVariant')" @click="openEdit(item)"><Pencil class="h-4 w-4" /></Button>
                      <Button v-if="!isDisabledTombstone(item)" variant="ghost" size="icon-sm" class="text-gray-400 hover:text-red-600" :aria-label="t('requestPatchVariant.actions.deleteVariant')" :disabled="isBusy(item.variant.id)" @click="askDelete(item)"><Trash2 class="h-4 w-4" /></Button>
                    </div>
                  </TableCell>
                </TableRow>
              </TableBody>
            </Table>
          </div>

          <div class="space-y-3 md:hidden">
            <MobileCrudCard v-for="item in variants" :key="item.variant.id" :title="variantLabel(item)" :description="`#${item.variant.id}`">
              <div class="flex flex-wrap gap-1.5">
                <Badge :variant="item.variant.is_enabled ? 'secondary' : 'outline'" class="font-mono text-[10px]">{{ item.variant.is_enabled ? t("requestPatchVariant.states.enabled") : t("requestPatchVariant.states.disabled") }}</Badge>
                <Badge variant="outline" class="font-mono text-[10px]">{{ t("requestPatchVariant.manager.ruleCount", { count: item.rules.length }) }}</Badge>
              </div>
              <p v-if="isDisabledTombstone(item)" class="mt-2 text-xs leading-5 text-gray-500">{{ t("requestPatchVariant.states.tombstoneDescription") }}</p>
              <p v-else-if="isMetadataOnly(item)" class="mt-2 text-xs leading-5 text-gray-500">{{ t("requestPatchVariant.states.metadataOverrideDescription") }}</p>
              <template #actions>
                <Button v-if="isDisabledTombstone(item)" variant="outline" size="sm" class="w-full justify-center" :disabled="isBusy(item.variant.id)" @click="restoreVariant(item)">{{ t("requestPatchVariant.actions.restore") }}</Button>
                <Button v-else variant="ghost" size="sm" class="w-full justify-center" @click="openEdit(item)"><Pencil class="mr-1.5 h-3.5 w-3.5" />{{ t("common.edit") }}</Button>
                <Button v-if="!isDisabledTombstone(item)" variant="ghost" size="sm" class="w-full justify-center text-gray-400 hover:text-red-600" :disabled="isBusy(item.variant.id)" @click="askDelete(item)"><Trash2 class="mr-1.5 h-3.5 w-3.5" />{{ t("common.delete") }}</Button>
              </template>
            </MobileCrudCard>
          </div>
        </template>
      </div>
    </div>
  </div>

  <RequestPatchVariantEditor
    v-model:open="isEditorOpen"
    :source-id="props.sourceId"
    :model-id="props.modelId"
    :variant="editingVariant"
    :on-preview="previewVariant"
    :on-save="saveVariant"
  />

  <PublicNameImpactDialog
    :open="publicNameMutation.open.value"
    :title="publicNameMutation.intent.value?.title ?? ''"
    :description="publicNameMutation.intent.value?.description ?? ''"
    :confirm-label="publicNameMutation.intent.value?.confirmLabel ?? ''"
    :classification="publicNameMutation.intent.value?.classification"
    :preview="publicNameMutation.mutation.preview.value"
    :phase="publicNameMutation.mutation.phase.value"
    :error="publicNameMutation.mutation.error.value"
    :committed-runtime-failure="publicNameMutation.mutation.committedRuntimeFailure.value"
    :refresh-error="publicNameMutation.mutation.refreshError.value"
    @cancel="publicNameMutation.close"
    @confirm="publicNameMutation.confirm"
    @repreview="publicNameMutation.repreview"
  />
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import PublicNameImpactDialog from "@/components/lifecycle/PublicNameImpactDialog.vue";
import MobileCrudCard from "@/components/MobileCrudCard.vue";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { normalizeError } from "@/utils/error";
import { toastController } from "@/services/uiFeedback";
import { normalizeLifecycleError } from "@/composables/lifecycleErrors";
import { usePublicNameDialog } from "@/composables/usePublicNameDialog";
import * as requestPatchService from "@/services/requestPatch";
import type {
  RequestPatchMutationApplyPayload,
  RequestPatchMutationPreview,
  RequestPatchMutationPreviewPayload,
  RequestPatchVariantAggregate,
  RequestPatchVariantInput,
} from "@/services/types";
import RequestPatchVariantEditor from "./RequestPatchVariantEditor.vue";
import { Loader2, Pencil, Plus, RefreshCw, Trash2 } from "lucide-vue-next";

const props = defineProps<{
  open: boolean;
  providerId?: number | null;
  modelId?: number | null;
  sourceId: number;
  title: string;
  mode: "source" | "model";
}>();

const { t } = useI18n();
const variants = ref<RequestPatchVariantAggregate[]>([]);
const isLoading = ref(false);
const isRefreshing = ref(false);
const loadError = ref<string | null>(null);
const isEditorOpen = ref(false);
const editingVariant = ref<RequestPatchVariantAggregate | null>(null);
const busyIds = ref(new Set<number>());

const suffixVariants = computed(() => variants.value.filter((item) => item.variant.current_suffix !== null));
const ruleCount = computed(() => variants.value.reduce((total, item) => total + item.rules.length, 0));

function isBusy(id: number) {
  return busyIds.value.has(id);
}

function isDisabledTombstone(item: RequestPatchVariantAggregate) {
  return !item.variant.is_enabled && item.rules.length === 0;
}

function isMetadataOnly(item: RequestPatchVariantAggregate) {
  return item.variant.is_enabled && item.rules.length === 0;
}

function variantLabel(item: RequestPatchVariantAggregate) {
  return item.variant.current_suffix ?? t("requestPatchVariant.states.base");
}

async function refresh() {
  const sourceId = props.sourceId;
  if (!sourceId || (props.mode === "source" && !props.providerId) || (props.mode === "model" && !props.modelId)) return;
  loadError.value = null;
  if (variants.value.length === 0) isLoading.value = true;
  else isRefreshing.value = true;
  try {
    const response = props.mode === "source"
      ? await requestPatchService.listSourceRequestPatchVariants(props.providerId!, sourceId)
      : await requestPatchService.listModelSourceRequestPatchVariants(props.modelId!, sourceId);
    variants.value = response.variants;
  } catch (error: unknown) {
    loadError.value = normalizeError(error, t("common.unknownError")).message;
  } finally {
    isLoading.value = false;
    isRefreshing.value = false;
  }
}

watch(() => [props.open, props.sourceId, props.providerId, props.modelId, props.mode], ([open]) => {
  if (open) void refresh();
}, { immediate: true });

function openCreate() {
  editingVariant.value = null;
  isEditorOpen.value = true;
}

function openEdit(item: RequestPatchVariantAggregate) {
  editingVariant.value = item;
  isEditorOpen.value = true;
}

function mutationIntent(
  payload: RequestPatchVariantInput,
): RequestPatchMutationPreviewPayload {
  return editingVariant.value
    ? {
        operation: "REPLACE",
        variant_id: editingVariant.value.variant.id,
        expected_revision: editingVariant.value.variant.revision,
        input: payload,
      }
    : { operation: "CREATE", input: payload };
}

function previewMutation(
  payload: RequestPatchMutationPreviewPayload,
): Promise<RequestPatchMutationPreview> {
  return props.mode === "source"
    ? requestPatchService.previewSourceRequestPatchMutation(
        props.providerId!,
        props.sourceId,
        payload,
      )
    : requestPatchService.previewModelSourceRequestPatchMutation(
        props.modelId!,
        props.sourceId,
        payload,
      );
}

function applyMutation(
  payload: RequestPatchMutationApplyPayload,
) {
  return props.mode === "source"
    ? requestPatchService.applySourceRequestPatchMutation(
        props.providerId!,
        props.sourceId,
        payload,
      )
    : requestPatchService.applyModelSourceRequestPatchMutation(
        props.modelId!,
        props.sourceId,
        payload,
      );
}

function applyPayload(
  intent: RequestPatchMutationPreviewPayload,
  preview: RequestPatchMutationPreview,
): RequestPatchMutationApplyPayload {
  const common = {
    contract_version: preview.impact.contract_version,
    state_fingerprint: preview.state_fingerprint,
  } as const;
  if (intent.operation === "DELETE") return { ...intent, ...common };
  return {
    ...intent,
    variant_id:
      intent.operation === "CREATE" ? preview.impact.root.id : intent.variant_id,
    ...common,
  };
}

const publicNameMutation = usePublicNameDialog(refresh);

async function showMutationImpact(
  intent: RequestPatchMutationPreviewPayload,
  title: string,
  description: string,
  confirmLabel: string,
  classification?: RequestPatchMutationPreview["classification"],
  successKey = "requestPatchVariant.alert.updated",
): Promise<void> {
  await publicNameMutation.show({
    title,
    description,
    confirmLabel,
    classification,
    preview: () => previewMutation(intent),
    apply: (accepted) =>
      applyMutation(
        applyPayload(intent, {
          operation: intent.operation,
          classification: classification ?? "DESTRUCTIVE",
          impact: accepted.impact,
          state_fingerprint: accepted.state_fingerprint,
        }),
      ),
    onApplied: () => {
      isEditorOpen.value = false;
      toastController.success(t(successKey));
    },
    onCommitted: () => {
      isEditorOpen.value = false;
      toastController.warn(
        t("publicNameImpact.committedTitle"),
        t("publicNameImpact.committedDescription"),
      );
    },
  });
}

async function askDelete(item: RequestPatchVariantAggregate) {
  const restoring = isDisabledTombstone(item);
  const intent: RequestPatchMutationPreviewPayload = {
    operation: "DELETE",
    variant_id: item.variant.id,
    expected_revision: item.variant.revision,
  };
  await showMutationImpact(
    intent,
    t(restoring ? "requestPatchVariant.restore.title" : "requestPatchVariant.delete.title"),
    t(restoring ? "requestPatchVariant.restore.description" : "requestPatchVariant.delete.description", {
      variant: variantLabel(item),
    }),
    t(restoring ? "requestPatchVariant.restore.confirm" : "common.delete"),
    undefined,
    restoring ? "requestPatchVariant.alert.restored" : "requestPatchVariant.alert.deleted",
  );
}

async function restoreVariant(item: RequestPatchVariantAggregate) {
  await askDelete(item);
}

function previewVariant(payload: RequestPatchVariantInput): Promise<RequestPatchMutationPreview> {
  return previewMutation(mutationIntent(payload));
}

async function saveVariant(
  payload: RequestPatchVariantInput,
  preview: RequestPatchMutationPreview,
): Promise<boolean> {
  const intent = mutationIntent(payload);
  if (preview.classification === "DESTRUCTIVE") {
    await showMutationImpact(
      intent,
      t("requestPatchVariant.impact.title"),
      t("requestPatchVariant.impact.description"),
      t("requestPatchVariant.impact.confirm"),
      preview.classification,
      editingVariant.value
        ? "requestPatchVariant.alert.updated"
        : "requestPatchVariant.alert.created",
    );
    return false;
  }
  try {
    await applyMutation(applyPayload(intent, preview));
    toastController.success(
      t(editingVariant.value ? "requestPatchVariant.alert.updated" : "requestPatchVariant.alert.created"),
    );
    await refresh();
    return true;
  } catch (error: unknown) {
    const mutationError = normalizeLifecycleError(error);
    if (mutationError.committedRuntimeFailure) {
      await refresh();
      toastController.warn(
        t("publicNameImpact.committedTitle"),
        t("publicNameImpact.committedDescription"),
      );
      return true;
    }
    toastController.error(t("requestPatchVariant.alert.saveFailed", { error: normalizeError(error, t("common.unknownError")).message }));
    return false;
  }
}
</script>
