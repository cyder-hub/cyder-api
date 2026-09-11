<script setup lang="ts">
import { onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { useRouter } from "vue-router";
import { useI18n } from "vue-i18n";
import { ArrowRight, CreditCard, Eye, Link2, Link2Off, Loader2, Search } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import * as modelService from "@/services/models";
import { getRateCardList } from "@/services/rateCards";
import type { BillingMode, ModelKind, ModelRateCardSummary, RateCardSummary } from "@/services/types";
import { confirm, toastController } from "@/services/uiFeedback";
import { normalizeError } from "@/utils/error";
import RateCardLatestVersionPopover from "../../rate-card/components/RateCardLatestVersionPopover.vue";
import ModelRateCardStatus from "../../model/components/ModelRateCardStatus.vue";
import {
  createCompatibleRateCardSearchController,
  createModelRateCardSearchState,
} from "../composables/modelRateCardState";

const props = defineProps<{
  modelId: number;
  modelRevision: number;
  modelKind: ModelKind;
  billingMode: BillingMode;
  rateCard: ModelRateCardSummary | null;
}>();
const emit = defineEmits<{ refresh: [] }>();
const { t } = useI18n();
const router = useRouter();
const searchState = reactive(createModelRateCardSearchState());
const searchController = createCompatibleRateCardSearchController(
  getRateCardList,
  () => props.modelKind,
  searchState,
);
const mutationLoading = ref(false);
const mutationError = ref<string | null>(null);

async function mutate(currentRateCardId: number | null, message: string): Promise<boolean> {
  mutationLoading.value = true;
  mutationError.value = null;
  try {
    await modelService.updateModelRateCard(props.modelId, {
      expected_revision: props.modelRevision,
      billing_mode: props.billingMode,
      current_rate_card_id: currentRateCardId,
    });
    toastController.success(message);
    emit("refresh");
    await searchController.run(searchState.query);
    return true;
  } catch (error) {
    mutationError.value = normalizeError(error, t("common.unknownError")).message;
    return false;
  } finally {
    mutationLoading.value = false;
  }
}

async function bind(candidate: RateCardSummary): Promise<boolean> {
  if (mutationLoading.value) return false;
  if (!candidate.current_version) {
    const accepted = await confirm({
      title: t("modelRateCard.confirm.noEffectiveTitle"),
      description: t("modelRateCard.confirm.noEffectiveDescription", {
        name: candidate.name,
        currency: candidate.currency_code,
      }),
      confirmText: t("modelRateCard.actions.bindWithoutCurrent"),
    });
    if (!accepted) return false;
  }
  return mutate(
    candidate.id,
    props.rateCard ? t("modelRateCard.messages.switched") : t("modelRateCard.messages.bound"),
  );
}

async function unbind(): Promise<void> {
  if (!props.rateCard || mutationLoading.value) return;
  if (!(await confirm({
    title: t("modelRateCard.confirm.unbindTitle"),
    description: t("modelRateCard.confirm.unbindDescription", { name: props.rateCard.name }),
    confirmText: t("modelRateCard.actions.unbind"),
  }))) return;
  await mutate(null, t("modelRateCard.messages.unbound"));
}

function openRateCard(rateCardId: number): void {
  void router.push({ name: "RateCardEdit", params: { id: rateCardId }, query: { returnTo: `/model/edit/${props.modelId}` } });
}

function warningLabel(warning: string): string {
  return t(`rateCardPage.warning.${warning}`);
}

watch(() => props.modelKind, () => void searchController.run(searchState.query));
onMounted(() => void searchController.run());
onBeforeUnmount(() => searchController.stop());
</script>

<template>
  <section class="space-y-5 rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
      <div>
        <div class="flex items-center gap-2"><CreditCard class="h-4 w-4 text-gray-500" /><h2 class="text-base font-semibold text-gray-900">{{ t("modelRateCard.title") }}</h2></div>
        <p class="mt-1 text-sm leading-6 text-gray-500">{{ t(billingMode === "FREE" ? "modelRateCard.descriptionFree" : "modelRateCard.descriptionMetered") }}</p>
      </div>
      <div class="grid grid-cols-1 gap-2 sm:flex">
        <RateCardLatestVersionPopover
          v-if="rateCard"
          :rate-card-id="rateCard.rate_card_id"
          :rate-card-name="rateCard.name"
        >
          <Button variant="ghost" size="sm">
            <Eye data-icon="inline-start" />{{ t("modelRateCard.actions.preview") }}
          </Button>
        </RateCardLatestVersionPopover>
        <Button v-if="rateCard" variant="outline" size="sm" @click="openRateCard(rateCard.rate_card_id)">{{ t("modelRateCard.actions.advanced") }}<ArrowRight class="h-4 w-4" /></Button>
        <Button v-if="rateCard" variant="outline" size="sm" :disabled="mutationLoading" @click="unbind"><Link2Off class="h-4 w-4" />{{ t("modelRateCard.actions.unbind") }}</Button>
      </div>
    </div>

    <div class="rounded-lg border border-gray-200 bg-gray-50 p-3">
      <p class="text-xs font-medium uppercase tracking-wide text-gray-500">{{ t("modelRateCard.current") }}</p>
      <ModelRateCardStatus class="mt-2" :rate-card="rateCard" />
      <p v-if="rateCard?.warnings.length" class="mt-2 text-xs text-amber-700">{{ rateCard.warnings.map(warningLabel).join(" · ") }}</p>
      <p v-if="billingMode === 'METERED' && !rateCard" role="alert" class="mt-2 text-xs font-medium text-amber-700">{{ t("modelRateCard.missingMeteredBinding") }}</p>
      <p v-if="billingMode === 'FREE'" class="mt-2 text-xs text-gray-500">{{ t("modelRateCard.freePrebindingHint") }}</p>
    </div>

    <div class="space-y-3 border-t border-gray-100 pt-5">
      <div><h3 class="text-sm font-semibold text-gray-900">{{ t("modelRateCard.search.title") }}</h3><p class="mt-1 text-xs text-gray-500">{{ t("modelRateCard.search.hint", { kind: modelKind }) }}</p></div>
      <div class="relative"><Search class="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-gray-400" /><Input :model-value="searchState.query" class="pl-9" :aria-label="t('modelRateCard.search.title')" :placeholder="t('modelRateCard.search.placeholder')" @update:model-value="searchController.schedule(String($event))" /></div>
      <div v-if="searchState.loading" class="flex items-center gap-2 py-4 text-sm text-gray-500"><Loader2 class="h-4 w-4 animate-spin" />{{ t("modelRateCard.search.loading") }}</div>
      <p v-else-if="searchState.error" role="alert" class="rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-700">{{ searchState.error }}</p>
      <p v-else-if="!searchState.items.length" class="rounded-lg border border-dashed border-gray-200 py-6 text-center text-sm text-gray-500">{{ t("modelRateCard.search.empty") }}</p>
      <div v-else class="grid grid-cols-1 gap-2 lg:grid-cols-2">
        <article v-for="candidate in searchState.items" :key="candidate.id" class="flex flex-col gap-3 rounded-lg border border-gray-200 p-3 sm:flex-row sm:items-center sm:justify-between">
          <div class="min-w-0"><p class="truncate text-sm font-medium text-gray-900">{{ candidate.name }}</p><div class="mt-1 flex flex-wrap gap-1.5"><Badge variant="outline">{{ candidate.currency_code }}</Badge><Badge v-if="!candidate.current_version" variant="outline" class="border-amber-300 text-amber-700">{{ t("modelRateCard.search.noCurrent") }}</Badge></div></div>
          <div class="flex shrink-0 items-center gap-1">
            <RateCardLatestVersionPopover :rate-card-id="candidate.id" :rate-card-name="candidate.name">
              <Button variant="ghost" size="sm">
                <Eye data-icon="inline-start" />{{ t("modelRateCard.actions.preview") }}
              </Button>
            </RateCardLatestVersionPopover>
            <Button size="sm" :disabled="mutationLoading || candidate.id === rateCard?.rate_card_id" @click="bind(candidate)"><Link2 class="h-4 w-4" />{{ rateCard ? t("modelRateCard.actions.switch") : t("modelRateCard.actions.bind") }}</Button>
          </div>
        </article>
      </div>
    </div>
    <p v-if="mutationError" role="alert" class="rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-700">{{ mutationError }}</p>
  </section>
</template>
