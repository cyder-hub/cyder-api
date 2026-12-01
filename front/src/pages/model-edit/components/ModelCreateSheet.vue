<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { computed, reactive, ref, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { RouteName } from "@/router/route-names";
import { modelCommittedReceipt } from "../composables/modelCommittedReceipt";
import { Loader2, X } from "lucide-vue-next";

import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import {
  Drawer,
  DrawerContent,
  DrawerDescription,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import * as modelService from "@/services/models";
import { getRateCardList } from "@/services/rateCards";
import { toastController } from "@/services/uiFeedback";
import { useModelStore } from "@/store/modelStore";
import ModelBaseInfoForm from "./ModelBaseInfoForm.vue";
import type { EditingModelData } from "../types";
import { hydrateModelNames, modelNameError, normalizedModelNames } from "../composables/modelNameState";
import { billingScenesForCapabilities, compatibleRateCards } from "../composables/modelRateCardState";
import { includesCost, requiresWallet, withCost, withWallet } from "@/utils/accounting";
import type { AccountingMode, BillingScene, ChannelType, ProviderSummaryItem, RateCardDetail } from "@/services/types";

const props = defineProps<{
  open: boolean;
  providerId: number | null;
  providerKey: string;
  channelType?: ChannelType;
  providers?: ProviderSummaryItem[];
  defaultProviderId?: number | null;
}>();
const emit = defineEmits<{
  "update:open": [value: boolean];
  saved: [model: EditingModelData];
}>();
const { t } = useI18n();
const isDesktop = useMediaQuery("(min-width: 768px)");
const modelStore = useModelStore();
const router = useRouter();
const isOpen = computed({
  get: () => props.open,
  set: (value: boolean) => emit("update:open", value),
});
const isSaving = ref(false);
const error = ref<string | null>(null);
const selectedProviderId = ref<string>("NONE");
const draft = ref<EditingModelData>(emptyDraft());
const scenes = computed(() => billingScenesForCapabilities(draft.value.capabilities));

const needsProviderSelection = computed(() => props.providerId === null && Boolean(props.providers?.length));
const chosenProvider = computed(() => {
  if (props.providerId !== null) return null;
  if (selectedProviderId.value === "NONE") return null;
  const id = Number(selectedProviderId.value);
  return props.providers?.find((item) => item.id === id) ?? null;
});
const effectiveProviderId = computed(() => props.providerId ?? chosenProvider.value?.id ?? null);
const effectiveProviderKey = computed(() => (props.providerId !== null ? props.providerKey : chosenProvider.value?.provider_key ?? ""));
const effectiveChannelType = computed(() => (props.providerId !== null ? props.channelType : chosenProvider.value?.channel_type));

interface CreatePolicy {
  mode: AccountingMode;
  rateCardId: string;
  cards: RateCardDetail[];
  loaded: boolean;
  loading: boolean;
  loadError: string | null;
}
const policies = reactive<Record<string, CreatePolicy>>({});
function policy(scene: BillingScene): CreatePolicy {
  return (policies[scene] ??= {
    mode: "COST_ONLY",
    rateCardId: "NONE",
    cards: [],
    loaded: false,
    loading: false,
    loadError: null,
  });
}
async function loadCards(scene: BillingScene): Promise<void> {
  const current = policy(scene);
  if (current.loaded || current.loading) return;
  current.loading = true;
  current.loadError = null;
  try {
    current.cards = compatibleRateCards(await getRateCardList({ scene }), scene);
    current.loaded = true;
  } catch {
    current.loadError = t("rateCard.errors.loadCards");
  } finally {
    current.loading = false;
  }
}
function setWallet(scene: BillingScene, enabled: boolean): void {
  const current = policy(scene);
  current.mode = withWallet(current.mode, enabled);
}
function setCost(scene: BillingScene, enabled: boolean): void {
  const current = policy(scene);
  current.mode = withCost(current.mode, enabled);
}

function emptyDraft(providerId = props.providerId ?? 0): EditingModelData {
  return {
    id: 0,
    revision: 0,
    provider_id: providerId,
    ...hydrateModelNames({ public_name: "", upstream_model_name: "" }),
    capabilities: ["CONVERSATION"],
    default_image_tool_model_id: null,
    billing_profiles: [],
    is_enabled: true,
    direct_access_enabled: true,
    channel_operations: [],
  };
}

function initialProviderSelection(): string {
  if (props.providerId !== null) return String(props.providerId);
  const list = props.providers ?? [];
  if (props.defaultProviderId && list.some((item) => item.id === props.defaultProviderId)) {
    return String(props.defaultProviderId);
  }
  if (list.length === 1) return String(list[0].id);
  return "NONE";
}

function handleProviderSelect(value: unknown): void {
  selectedProviderId.value = String(value);
  const nextId = selectedProviderId.value === "NONE" ? 0 : Number(selectedProviderId.value);
  if (draft.value.provider_id !== nextId) {
    draft.value.provider_id = nextId;
    draft.value.default_image_tool_model_id = null;
  }
  error.value = null;
}

watch(
  () => props.open,
  (open) => {
    if (!open) return;
    selectedProviderId.value = initialProviderSelection();
    const initialId =
      props.providerId ??
      (selectedProviderId.value === "NONE" ? 0 : Number(selectedProviderId.value));
    draft.value = emptyDraft(initialId);
    for (const scene of Object.keys(policies)) delete policies[scene];
    error.value = null;
    void modelStore.fetchModels().catch(() => undefined);
  },
);
watch([() => props.open, scenes], ([open, activeScenes]) => {
  if (!open) return;
  for (const scene of activeScenes) void loadCards(scene);
}, { immediate: true });

function projectSaved(saved: Awaited<ReturnType<typeof modelService.createModel>>): EditingModelData {
  return {
    id: saved.id,
    revision: saved.revision,
    provider_id: saved.provider_id,
    ...hydrateModelNames(saved),
    capabilities: [...saved.capabilities],
    default_image_tool_model_id: saved.default_image_tool_model_id,
    billing_profiles: [...saved.billing_profiles],
    is_enabled: saved.is_enabled,
    direct_access_enabled: saved.direct_access_enabled,
    channel_operations: [...saved.channel_operations],
  };
}

async function handleSave(): Promise<void> {
  if (isSaving.value) return;
  const targetProviderId = effectiveProviderId.value;
  if (!targetProviderId) {
    error.value = t(needsProviderSelection.value ? "modelPage.selectProvider" : "providerEditPage.alert.providerNotSavedForModel");
    return;
  }
  const nameError = modelNameError(draft.value);
  if (nameError) {
    toastController.warn(t(`modelNaming.errors.${nameError}`));
    return;
  }
  if (scenes.value.some((scene) => requiresWallet(policy(scene).mode) && policy(scene).rateCardId === "NONE")) {
    error.value = t("rateCard.errors.meteredBinding");
    return;
  }
  isSaving.value = true;
  error.value = null;
  try {
    const saved = await modelService.createModel({
      provider_id: targetProviderId,
      ...normalizedModelNames(draft.value),
      capabilities: draft.value.capabilities,
      default_image_tool_model_id: draft.value.default_image_tool_model_id,
      is_enabled: draft.value.is_enabled,
      direct_access_enabled: draft.value.direct_access_enabled,
      billing_profiles: scenes.value.map(
        (scene) => ({
          scene,
          accounting_mode: policy(scene).mode,
          rate_card_id: policy(scene).rateCardId === "NONE" ? null : Number(policy(scene).rateCardId),
        }),
      ),
    });
    const projected = projectSaved(saved);
    void modelStore.fetchModels().catch(() => undefined);
    toastController.success(t("modelEditPage.alert.createSuccess"));
    emit("saved", projected);
    isOpen.value = false;
  } catch (caught) {
    const receipt = modelCommittedReceipt(caught);
    if (receipt) {
      isOpen.value = false;
      toastController.warn(t("modelEditPage.alert.committedSyncFailed"));
      try {
        const saved = await modelService.getModelDetail(receipt.resource_id);
        emit("saved", projectSaved(saved));
      } catch {
        toastController.warn(t("modelEditPage.alert.committedReadFailed"));
        void router.push({ name: RouteName.ModelEdit, params: { id: receipt.resource_id } });
      }
      void modelStore.fetchModels().catch(() => undefined);
      return;
    }
    const message = caught instanceof Error ? caught.message : t("common.unknownError");
    error.value = message;
    toastController.error(t("modelEditPage.alert.createFailed", { error: message }));
  } finally {
    isSaving.value = false;
  }
}
</script>

<template>
  <Drawer v-model:open="isOpen" :direction="isDesktop ? 'right' : 'bottom'" :handle-only="true">
    <DrawerContent
      data-vaul-no-drag
      class="select-text! flex max-h-[92dvh] flex-col p-0 outline-none md:ml-auto md:h-full md:max-h-none md:w-full md:max-w-2xl md:rounded-none"
    >
      <DrawerHeader class="flex flex-row items-start justify-between gap-3 border-b border-gray-200/80 px-4 py-4 text-left sm:px-6">
        <div class="min-w-0">
          <DrawerTitle class="text-base font-semibold text-gray-900">
            {{ t("modelEditPage.createTitle") }}
          </DrawerTitle>
          <DrawerDescription class="mt-0.5 text-xs leading-5 text-gray-500">
            {{ t("modelEditPage.createDescription") }}
          </DrawerDescription>
        </div>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          class="h-8 w-8 shrink-0 text-gray-500 hover:text-gray-900"
          :aria-label="t('common.close')"
          @click="isOpen = false"
        >
          <X class="h-4 w-4" />
        </Button>
      </DrawerHeader>
      <div class="min-h-0 flex-1 overflow-y-auto px-4 py-5 sm:px-6">
        <div v-if="needsProviderSelection" class="mb-5 space-y-1.5 rounded-xl border border-gray-200/80 bg-gray-50/60 p-4">
          <Label for="create-model-provider" class="text-gray-700">
            {{ t("modelPage.filters.provider") }}<span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Select :model-value="selectedProviderId" @update:model-value="handleProviderSelect">
            <SelectTrigger id="create-model-provider" class="w-full bg-white">
              <SelectValue :placeholder="t('modelPage.selectProvider')" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="NONE">{{ t("modelPage.selectProvider") }}</SelectItem>
              <SelectItem v-for="provider in providers" :key="provider.id" :value="String(provider.id)">
                {{ provider.name }} · {{ provider.provider_key }}
              </SelectItem>
            </SelectContent>
          </Select>
        </div>

        <ModelBaseInfoForm
          v-model:editing-data="draft"
          :models="modelStore.models"
          :channel-type="effectiveChannelType"
          :provider-key="effectiveProviderKey"
        />
        <section v-if="scenes.length" class="mt-5 space-y-3 rounded-xl border border-gray-200/80 bg-gray-50/40 p-4" data-create-accounting>
          <div class="flex items-center gap-1.5">
            <h3 class="text-sm font-semibold text-gray-900">{{ t("rateCard.modelBillingTitle") }}</h3>
            <HelpHint :label="$t('common.details')" :content="t('rateCard.modelBillingHint')" />
          </div>
          <article v-for="scene in scenes" :key="scene" class="space-y-3 rounded-lg border border-gray-200/80 bg-white p-3.5">
            <h4 class="text-sm font-medium text-gray-900">{{ t(`modelCapabilities.items.${scene}.label`) }}</h4>
            <div class="flex items-start justify-between gap-3">
              <div class="flex items-center gap-1.5">
                <Label :for="`create-wallet-${scene}`" class="cursor-pointer">{{ t("rateCard.walletDebit") }}</Label>
                <HelpHint :label="$t('common.details')" :content="t('rateCard.walletDebitHint')" />
              </div>
              <Switch :id="`create-wallet-${scene}`" :model-value="requiresWallet(policy(scene).mode)" @update:model-value="setWallet(scene, $event)" />
            </div>
            <div class="flex items-start justify-between gap-3 border-t border-gray-100 pt-3">
              <div class="flex items-center gap-1.5">
                <Label :for="`create-cost-${scene}`" class="cursor-pointer">{{ t("rateCard.includeCost") }}</Label>
                <HelpHint :label="$t('common.details')" :content="t('rateCard.includeCostHint')" />
              </div>
              <Switch :id="`create-cost-${scene}`" :model-value="includesCost(policy(scene).mode)" @update:model-value="setCost(scene, $event)" />
            </div>
            <div class="border-t border-gray-100 pt-3">
              <Label>{{ t("rateCard.rateCard") }}</Label>
              <Select :model-value="policy(scene).rateCardId" @update:model-value="policy(scene).rateCardId = String($event)">
                <SelectTrigger class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="NONE">{{ t("rateCard.unbound") }}</SelectItem>
                  <SelectItem v-for="card in policy(scene).cards" :key="card.id" :value="String(card.id)">{{ card.name }} · {{ card.currency_code }}</SelectItem>
                </SelectContent>
              </Select>
              <p v-if="policy(scene).loading" class="mt-1 text-xs text-gray-500">{{ t("common.loading") }}</p>
              <div v-if="policy(scene).loadError" class="mt-1 flex items-center gap-2 text-xs text-red-700" role="alert">
                <span>{{ policy(scene).loadError }}</span>
                <Button size="sm" variant="ghost" @click="loadCards(scene)">{{ t("common.retry") }}</Button>
              </div>
            </div>
          </article>
        </section>
        <div
          v-if="error"
          role="alert"
          class="mt-5 rounded-lg border border-red-200 bg-red-50 px-3.5 py-3 text-sm text-red-700"
        >
          {{ error }}
        </div>
      </div>
      <DrawerFooter class="border-t border-gray-200/80 px-4 py-3.5 sm:flex-row sm:justify-end sm:px-6">
        <Button variant="outline" class="w-full sm:w-auto" :disabled="isSaving" @click="isOpen = false">
          {{ t("common.cancel") }}
        </Button>
        <Button class="w-full sm:w-auto" :disabled="isSaving" @click="handleSave">
          <Loader2 v-if="isSaving" class="mr-1.5 h-4 w-4 animate-spin" />
          {{ t("common.save") }}
        </Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>
</template>
