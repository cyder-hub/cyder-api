<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, watch } from "vue";
import { Loader2, Search } from "lucide-vue-next";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { previewEffectivePromotion } from "@/services/promotions";
import type { ModelSummaryItem, ProviderSummaryItem } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import {
  formatUtcInput,
  formatUtcTimestamp,
  parseUtcInput,
} from "../composables/promotionForm";
import {
  createEffectivePromotionController,
  createEffectivePromotionState,
} from "../composables/effectivePromotionState";
import { promotionSnapshotLabel } from "../composables/promotionPresentation";

const props = defineProps<{
  providers: ProviderSummaryItem[];
  models: ModelSummaryItem[];
}>();

const providerId = ref("");
const modelId = ref("");
const pricingAt = ref(formatUtcInput(Date.now()));
const validationError = ref<string | null>(null);
const state = reactive(createEffectivePromotionState());
const controller = createEffectivePromotionController(
  previewEffectivePromotion,
  state,
);

const providerModels = computed(() => {
  const id = Number(providerId.value);
  return props.models.filter((model) => model.provider_id === id);
});

watch(providerId, () => {
  if (!providerModels.value.some((model) => String(model.id) === modelId.value)) {
    modelId.value = "";
  }
  state.result = null;
});

watch(modelId, () => {
  state.result = null;
});

async function preview(): Promise<void> {
  const provider = Number(providerId.value);
  const model = Number(modelId.value);
  const timestamp = parseUtcInput(pricingAt.value);
  if (
    !Number.isSafeInteger(provider) ||
    provider <= 0 ||
    !Number.isSafeInteger(model) ||
    model <= 0 ||
    timestamp === null ||
    !providerModels.value.some((item) => item.id === model)
  ) {
    validationError.value = "promotionPage.preview.validation";
    return;
  }
  validationError.value = null;
  await controller.load({
    provider_id: provider,
    model_id: model,
    pricing_at: timestamp,
  });
}

onBeforeUnmount(controller.stop);
</script>

<template>
  <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
    <div>
      <h2 class="text-sm font-semibold text-gray-900">{{ $t("promotionPage.preview.title") }}</h2>
      <p class="mt-1 text-xs leading-5 text-gray-500">{{ $t("promotionPage.preview.description") }}</p>
    </div>

    <form class="mt-4 grid grid-cols-1 gap-3 lg:grid-cols-[1fr_1fr_1fr_auto] lg:items-end" @submit.prevent="preview">
      <div class="space-y-1.5">
        <Label for="promotion-preview-provider">{{ $t("promotionPage.preview.provider") }}</Label>
        <Select v-model="providerId">
          <SelectTrigger id="promotion-preview-provider" class="w-full">
            <SelectValue :placeholder="$t('promotionPage.preview.providerPlaceholder')" />
          </SelectTrigger>
          <SelectContent>
            <SelectItem v-for="provider in providers" :key="provider.id" :value="String(provider.id)">
              {{ provider.name }} · {{ provider.provider_key }} · #{{ provider.id }}
            </SelectItem>
          </SelectContent>
        </Select>
      </div>
      <div class="space-y-1.5">
        <Label for="promotion-preview-model">{{ $t("promotionPage.preview.model") }}</Label>
        <Select v-model="modelId" :disabled="!providerId">
          <SelectTrigger id="promotion-preview-model" class="w-full">
            <SelectValue :placeholder="$t('promotionPage.preview.modelPlaceholder')" />
          </SelectTrigger>
          <SelectContent>
            <SelectItem v-for="model in providerModels" :key="model.id" :value="String(model.id)">
              {{ model.model_name }} · #{{ model.id }}
            </SelectItem>
          </SelectContent>
        </Select>
      </div>
      <div class="space-y-1.5">
        <Label for="promotion-preview-time">{{ $t("promotionPage.preview.pricingAt") }}</Label>
        <Input id="promotion-preview-time" v-model="pricingAt" type="datetime-local" step="1" />
      </div>
      <Button type="submit" class="w-full lg:w-auto" :disabled="state.loading">
        <Loader2 v-if="state.loading" class="h-4 w-4 animate-spin" />
        <Search v-else class="h-4 w-4" />
        {{ $t("promotionPage.preview.action") }}
      </Button>
    </form>

    <p v-if="validationError" role="alert" class="mt-3 text-xs text-red-600">
      {{ $t(validationError) }}
    </p>
    <div v-if="state.error" role="alert" class="mt-3 rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700">
      {{ state.error }}
    </div>

    <div v-if="state.result" class="mt-4 grid grid-cols-1 gap-3 lg:grid-cols-3">
      <div class="rounded-lg border border-gray-200 p-3">
        <div class="text-xs font-medium uppercase tracking-wide text-gray-500">{{ $t("promotionPage.preview.providerCandidate") }}</div>
        <div class="mt-2 font-mono text-sm text-gray-800">{{ promotionSnapshotLabel(state.result.provider_candidate) }}</div>
      </div>
      <div class="rounded-lg border border-gray-200 p-3">
        <div class="text-xs font-medium uppercase tracking-wide text-gray-500">{{ $t("promotionPage.preview.modelCandidate") }}</div>
        <div class="mt-2 font-mono text-sm text-gray-800">{{ promotionSnapshotLabel(state.result.model_candidate) }}</div>
      </div>
      <div class="rounded-lg border border-gray-900 bg-gray-50 p-3">
        <div class="text-xs font-medium uppercase tracking-wide text-gray-500">{{ $t("promotionPage.preview.winner") }}</div>
        <div class="mt-2 font-mono text-sm font-semibold text-gray-900">{{ promotionSnapshotLabel(state.result.winner) }}</div>
        <div class="mt-2 text-xs text-gray-600">{{ $t(`promotion.overrideReason.${state.result.override_reason}`) }}</div>
      </div>
      <p class="text-xs text-gray-500 lg:col-span-3">
        {{ $t("promotionPage.preview.evaluatedAt", { utc: formatUtcTimestamp(state.result.pricing_at), local: formatTimestamp(state.result.pricing_at) }) }}
      </p>
    </div>
  </section>
</template>
