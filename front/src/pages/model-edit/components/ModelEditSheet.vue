<script setup lang="ts">
import { computed, toRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import {
  Drawer,
  DrawerContent,
  DrawerHeader,
  DrawerTitle,
  DrawerFooter,
} from "@/components/ui/drawer";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Loader2 } from "lucide-vue-next";
import ModelBaseInfoForm from "./ModelBaseInfoForm.vue";
import ModelBillingStatus from "@/pages/model/components/ModelBillingStatus.vue";
import { buildModelBillingReadinessView } from "@/pages/model/composables/modelBillingViewModel";
import ModelSourceConfigEditor from "@/components/model-source-config/ModelSourceConfigEditor.vue";
import ModelRequestPatchPanel from "./ModelRequestPatchPanel.vue";
import { useModelEdit } from "../composables/useModelEdit";
import type { EditingModelData } from "../types";

const props = defineProps<{
  open: boolean;
  modelId: number | null;
}>();

const emit = defineEmits<{
  "update:open": [value: boolean];
  "saved": [model: EditingModelData];
}>();

const isOpen = computed({
  get: () => props.open,
  set: (val) => emit("update:open", val),
});

const modelIdRef = toRef(props, "modelId");

const { t } = useI18n();
const router = useRouter();
const {
  isLoading,
  isSaving,
  modelDetail,
  editingData,
  providerSources,
  sourceConfigSummary,
  sourceConfigDraft,
  isSourceConfigDirty,
  isSourceConfigSaving,
  sourceConfigError,
  sourceConfigExplain,
  currentProvider,
  fetchData,
  handleSaveModel,
  handleSaveSourceConfig,
  handleExplainSourceConfig,
} = useModelEdit(modelIdRef, false);

const billingReadinessView = computed(() =>
  modelDetail.value
    ? buildModelBillingReadinessView(modelDetail.value.billing_readiness)
    : null,
);

const openRateCardSetup = () => {
  if (!editingData.value) return;
  isOpen.value = false;
  void router.push({
    path: `/model/edit/${editingData.value.id}`,
    hash: "#model-rate-card-panel",
  });
};

watch(
  [() => props.open, () => props.modelId],
  ([open, modelId]) => {
    if (open && modelId !== null) {
      void fetchData();
    }
  },
  { immediate: true },
);

const onSaveAndClose = async () => {
  const saved = await handleSaveModel();
  if (!saved || !editingData.value) return;

  // The footer is the aggregate Save action for this drawer. Persist the
  // independently editable Source Config before closing so its draft cannot
  // be replaced by fetchData() on the next open.
  const sourceConfigSaved = await handleSaveSourceConfig();
  if (!sourceConfigSaved || !editingData.value) return;

  emit("saved", {
    ...editingData.value,
    source_config: sourceConfigSummary.value ?? undefined,
    rate_card: modelDetail.value?.rate_card,
    billing_readiness: modelDetail.value?.billing_readiness,
  });
  isOpen.value = false;
};

const onSaveSourceConfig = async () => {
  const saved = await handleSaveSourceConfig();
  if (!saved || !editingData.value) return;

  emit("saved", {
    ...editingData.value,
    source_config: sourceConfigSummary.value ?? undefined,
    rate_card: modelDetail.value?.rate_card,
    billing_readiness: modelDetail.value?.billing_readiness,
  });
};
</script>

<template>
  <Drawer direction="right" v-model:open="isOpen">
    <DrawerContent class="flex flex-col p-0 outline-none">
      <DrawerHeader class="border-b border-gray-100 px-4 py-4 sm:px-6">
        <DrawerTitle class="pr-8 text-base font-semibold text-gray-900 sm:text-lg">
          {{ t("modelEditPage.title") }}
        </DrawerTitle>
      </DrawerHeader>

      <div class="min-h-0 flex-1 overflow-y-auto px-4 py-4 sm:px-6">
        <div v-if="isLoading" class="flex items-center justify-center py-16">
          <Loader2 class="h-5 w-5 animate-spin text-gray-400 mr-2" />
          <span class="text-sm text-gray-500">{{ t("modelEditPage.loading") }}</span>
        </div>

        <div v-else-if="!modelDetail" class="flex flex-col items-center justify-center py-20">
          <div class="bg-destructive/10 text-destructive border border-destructive/20 rounded-lg p-6 text-center">
            <p class="text-sm font-medium">
              {{ t("modelEditPage.alert.loadDataFailed", { modelId: modelId }) }}
            </p>
            <Button class="mt-4" @click="fetchData">{{ t("common.retry") }}</Button>
          </div>
        </div>

        <div v-else-if="editingData" class="space-y-6">
          <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
            <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
              <div class="min-w-0">
                <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">
                  {{ t("modelEditPage.providerSummary.title") }}
                </p>
                <h2 class="mt-1 text-base font-semibold text-gray-900">
                  {{ currentProvider?.name || t("modelEditPage.providerSummary.unknown") }}
                </h2>
                <p class="mt-1 font-mono text-xs text-gray-500">
                  {{ currentProvider?.provider_key || "/" }}
                </p>
              </div>
              <Badge
                :variant="currentProvider?.is_enabled ? 'secondary' : 'outline'"
                class="w-fit font-mono text-[11px]"
              >
                {{ currentProvider?.is_enabled ? t("modelEditPage.providerSummary.enabled") : t("modelEditPage.providerSummary.disabled") }}
              </Badge>
            </div>
          </section>

          <ModelBaseInfoForm v-model:editingData="editingData" />

          <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
            <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
              <div class="min-w-0">
                <h2 class="text-sm font-semibold text-gray-900">
                  {{ t("modelBilling.readinessTitle") }}
                </h2>
                <ModelBillingStatus
                  class="mt-2"
                  :billing-mode="modelDetail.model.billing_mode"
                  :readiness="modelDetail.billing_readiness"
                  show-description
                />
              </div>
              <Button
                v-if="billingReadinessView?.needsRateCardAction"
                variant="outline"
                class="w-full sm:w-auto"
                @click="openRateCardSetup"
              >
                {{ t("modelBilling.openRateCard") }}
              </Button>
            </div>
          </section>

          <ModelSourceConfigEditor
            v-model="sourceConfigDraft"
            :sources="providerSources"
            :summary="sourceConfigSummary"
            :explain="sourceConfigExplain"
            :dirty="isSourceConfigDirty"
            :saving="isSourceConfigSaving"
            :error="sourceConfigError"
            @save="onSaveSourceConfig"
            @explain="handleExplainSourceConfig"
          />

          <ModelRequestPatchPanel
            :model-id="editingData.id"
            :provider-id="editingData.provider_id"
            :provider-name="currentProvider?.name"
            :provider-key="currentProvider?.provider_key"
            :sources="providerSources"
            :source-config="sourceConfigSummary"
          />
        </div>
      </div>

      <DrawerFooter class="border-t border-gray-100 px-4 py-4 sm:flex-row sm:justify-end sm:px-6">
        <Button variant="ghost" class="w-full text-gray-600 sm:w-auto" @click="isOpen = false">
          {{ t("common.cancel") }}
        </Button>
        <Button
          variant="default"
          class="w-full sm:w-auto"
          :disabled="!editingData || isSaving"
          @click="onSaveAndClose"
        >
          {{ isSaving ? t("common.saving") : t("common.save") }}
        </Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>

</template>
