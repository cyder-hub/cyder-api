<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { RouteName } from "@/router/route-names";
import { computed, onMounted, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Calculator, ExternalLink, Loader2, Save, Search, Unlink } from "lucide-vue-next";
import PriceSimulationDialog from "@/components/pricing/PriceSimulationDialog.vue";
import type { PriceSimulationTarget } from "@/services/priceSimulation";
import { useRouter } from "vue-router";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import * as modelService from "@/services/models";
import { modelCommittedReceipt } from "../composables/modelCommittedReceipt";
import { getRateCardList } from "@/services/rateCards";
import type {
  AccountingMode,
  BillingScene,
  ModelBillingProfile,
  ModelCapability,
  RateCardDetail,
} from "@/services/types";
import { toastController } from "@/services/uiFeedback";
import { normalizeError } from "@/utils/error";
import { includesCost, requiresWallet, withCost, withWallet } from "@/utils/accounting";
import {
  billingScenesForCapabilities,
  compatibleRateCards,
  profileForScene,
} from "../composables/modelRateCardState";

const props = defineProps<{
  modelId: number;
  modelRevision: number;
  capabilities: ModelCapability[];
  billingProfiles: ModelBillingProfile[];
}>();
const emit = defineEmits<{ refresh: [] }>();
const router = useRouter();
const { t } = useI18n();
interface Draft {
  accountingMode: AccountingMode;
  rateCardId: string;
  query: string;
  cards: RateCardDetail[];
  loading: boolean;
  saving: boolean;
  error: string | null;
}
const drafts = reactive<Record<string, Draft>>({});
const scenes = computed(() => billingScenesForCapabilities(props.capabilities));
const simulationOpen = ref(false);
const simulationScene = ref<BillingScene | null>(null);
const simulationTarget = computed<PriceSimulationTarget | null>(() => {
  if (!simulationScene.value) return null;
  const profile = profileForScene(props.billingProfiles, simulationScene.value);
  if (!profile) return null;
  const card = drafts[simulationScene.value]?.cards.find(card => card.id === profile.rate_card_id);
  return { kind: "MODEL_BINDING", modelId: props.modelId, modelRevision: props.modelRevision, profileRevision: profile.revision, scene: simulationScene.value, versions: card?.versions ?? [] };
});
function openSimulation(scene: BillingScene): void { simulationScene.value = scene; simulationOpen.value = true; }
function ensure(scene: BillingScene): Draft {
  const profile = profileForScene(props.billingProfiles, scene);
  const existing = drafts[scene];
  if (existing) return existing;
  return (drafts[scene] = {
    accountingMode: profile?.accounting_mode ?? "COST_ONLY",
    rateCardId: profile?.rate_card_id ? String(profile.rate_card_id) : "NONE",
    query: "",
    cards: [],
    loading: false,
    saving: false,
    error: null,
  });
}
async function load(scene: BillingScene): Promise<void> {
  const draft = ensure(scene);
  const selectedBeforeSearch = selectedCard(scene);
  draft.loading = true;
  draft.error = null;
  try {
    const returned = await getRateCardList({
      scene,
      ...(draft.query.trim() ? { name: draft.query.trim() } : {}),
    });
    const candidates = compatibleRateCards(returned, scene, draft.query);
    const boundId = profileForScene(props.billingProfiles, scene)?.rate_card_id;
    const retainedSelection =
      selectedBeforeSearch !== null &&
      selectedBeforeSearch.id === boundId &&
      selectedBeforeSearch.scene === scene
        ? selectedBeforeSearch
        : undefined;
    const bound =
      returned.find((card) => card.id === boundId && card.scene === scene) ??
      retainedSelection;
    draft.cards =
      bound && !candidates.some((card) => card.id === bound.id)
        ? [bound, ...candidates]
        : candidates;
  } catch (error) {
    draft.error = normalizeError(
      error,
      t("rateCard.errors.loadCards"),
    ).message;
  } finally {
    draft.loading = false;
  }
}
function selectedCard(scene: BillingScene): RateCardDetail | null {
  const draft = ensure(scene);
  return (
    draft.cards.find((card) => String(card.id) === draft.rateCardId) ?? null
  );
}
function selectCard(scene: BillingScene, value: unknown): void {
  const draft = ensure(scene);
  draft.rateCardId = String(value);
}
function clear(scene: BillingScene): void {
  const draft = ensure(scene);
  draft.rateCardId = "NONE";
}
function setWallet(scene: BillingScene, enabled: boolean): void {
  const draft = ensure(scene);
  draft.accountingMode = withWallet(draft.accountingMode, enabled);
}
function setCost(scene: BillingScene, enabled: boolean): void {
  const draft = ensure(scene);
  draft.accountingMode = withCost(draft.accountingMode, enabled);
}
async function save(scene: BillingScene): Promise<void> {
  const draft = ensure(scene);
  const profile = profileForScene(props.billingProfiles, scene);
  const bound = draft.rateCardId !== "NONE";
  if (requiresWallet(draft.accountingMode) && !bound) {
    draft.error = t("rateCard.errors.meteredBinding");
    return;
  }
  draft.saving = true;
  draft.error = null;
  try {
    await modelService.updateModelBillingProfile(props.modelId, scene, {
      expected_revision: profile?.revision ?? 0,
      accounting_mode: draft.accountingMode,
      rate_card_id: bound ? Number(draft.rateCardId) : null,
    });
    toastController.success(t("rateCard.messages.sceneSaved"));
    emit("refresh");
  } catch (error) {
    const receipt = modelCommittedReceipt(error);
    if (receipt?.resource_id === props.modelId) {
      draft.error = t("modelEditPage.alert.committedSyncFailed");
      toastController.warn(draft.error);
      emit("refresh");
      return;
    }
    draft.error = normalizeError(
      error,
      t("rateCard.errors.saveScene"),
    ).message;
  } finally {
    draft.saving = false;
  }
}
watch(
  () => props.billingProfiles,
  () => {
    for (const scene of scenes.value) {
      delete drafts[scene];
      ensure(scene);
      void load(scene);
    }
  },
  { deep: true },
);
onMounted(() => {
  for (const scene of scenes.value) {
    ensure(scene);
    void load(scene);
  }
});
</script>

<template>
  <section class="space-y-4">
    <div class="flex items-center gap-1.5">
      <h2 class="text-sm font-semibold text-gray-900">
        {{ $t("rateCard.modelBillingTitle") }}
      </h2>
      <HelpHint :label="$t('common.details')" :content="$t('rateCard.modelBillingHint')" />
    </div>
    <p
      v-if="!scenes.length"
      class="rounded-xl border border-dashed border-gray-200 bg-white py-8 text-center text-sm text-gray-500"
    >
      {{ $t("rateCard.noBillingScenes") }}
    </p>
    <article
      v-for="scene in scenes"
      :key="scene"
      class="rounded-xl border border-gray-200/80 bg-white p-4"
    >
      <div
        class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between"
      >
        <div>
          <h3 class="text-sm font-semibold text-gray-900">
            {{ $t(`modelCapabilities.items.${scene}.label`) }}
          </h3>
          <div class="mt-2 flex flex-wrap gap-1.5">
            <Badge
              :class="requiresWallet(ensure(scene).accountingMode) ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-600'"
              class="text-[11px] font-medium"
            >
              {{ $t(requiresWallet(ensure(scene).accountingMode) ? "rateCard.walletOn" : "rateCard.walletOff") }}
            </Badge>
            <Badge variant="outline" class="border-gray-200/80 bg-gray-50/80 text-[11px] font-normal text-gray-700">
              {{ $t(includesCost(ensure(scene).accountingMode) ? "rateCard.costOn" : "rateCard.costOff") }}
            </Badge>
            <Badge v-if="selectedCard(scene)" variant="outline" class="border-gray-200/80 font-mono text-[11px] text-gray-700">
              {{ selectedCard(scene)?.currency_code }}
            </Badge>
          </div>
        </div>
        <div class="flex flex-wrap items-center gap-1.5">
          <Button variant="outline" size="sm" :disabled="!profileForScene(billingProfiles, scene)" @click="openSimulation(scene)">
            <Calculator class="h-3.5 w-3.5" />{{ $t("priceSimulation.run") }}
          </Button>
          <Button
            v-if="selectedCard(scene)"
            variant="ghost"
            size="sm"
            @click="
              router.push({
                name: RouteName.RateCardEdit,
                params: { id: selectedCard(scene)?.id },
                query: { returnRoute: RouteName.Model, returnEdit: String(modelId) },
              })
            "
          >
            <ExternalLink class="h-3.5 w-3.5" />{{ $t("common.open") }}
          </Button>
        </div>
      </div>
      <div class="mt-4 grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div class="space-y-3 rounded-lg border border-gray-200/80 bg-gray-50/50 p-3.5" data-accounting-switches>
          <div class="flex items-start justify-between gap-3">
            <div class="flex items-center gap-1.5">
              <Label :for="`wallet-${scene}`" class="cursor-pointer">{{ $t("rateCard.walletDebit") }}</Label>
              <HelpHint :label="$t('common.details')" :content="$t('rateCard.walletDebitHint')" />
            </div>
            <Switch
              :id="`wallet-${scene}`"
              :model-value="requiresWallet(ensure(scene).accountingMode)"
              @update:model-value="setWallet(scene, $event)"
            />
          </div>
          <div class="flex items-start justify-between gap-3 border-t border-gray-200/60 pt-3">
            <div class="flex items-center gap-1.5">
              <Label :for="`cost-${scene}`" class="cursor-pointer">{{ $t("rateCard.includeCost") }}</Label>
              <HelpHint :label="$t('common.details')" :content="$t('rateCard.includeCostHint')" />
            </div>
            <Switch
              :id="`cost-${scene}`"
              :model-value="includesCost(ensure(scene).accountingMode)"
              @update:model-value="setCost(scene, $event)"
            />
          </div>
        </div>
        <div class="space-y-3">
          <div>
            <Label>{{ $t("rateCard.searchRateCard") }}</Label>
            <div class="relative mt-1.5">
              <Search
                class="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-gray-400"
              /><Input
                v-model="ensure(scene).query"
                class="pl-8.5"
                @keyup.enter="load(scene)"
              />
            </div>
          </div>
          <div>
            <Label>{{ $t("rateCard.rateCard") }}</Label>
            <Select
              :model-value="ensure(scene).rateCardId"
              @update:model-value="selectCard(scene, $event)"
            >
              <SelectTrigger class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="NONE">{{ $t("rateCard.unbound") }}</SelectItem>
                <SelectItem
                  v-for="card in ensure(scene).cards"
                  :key="card.id"
                  :value="String(card.id)"
                >
                  {{ card.name }} · {{ card.currency_code }}
                </SelectItem>
              </SelectContent>
            </Select>
            <p class="mt-1.5 text-xs leading-5 text-gray-500">
              {{ $t("rateCard.effectiveVersionAutomatic") }}
            </p>
            <p v-if="ensure(scene).rateCardId === 'NONE' && !requiresWallet(ensure(scene).accountingMode)" class="mt-1 text-xs leading-5 text-gray-500" data-accounting-without-card>
              {{ $t(ensure(scene).accountingMode === 'VALUATION_ONLY' ? 'rateCard.valuationWithoutCard' : 'rateCard.costWithoutCard') }}
            </p>
          </div>
        </div>
      </div>
      <p
        v-if="ensure(scene).loading"
        class="mt-3 flex items-center gap-2 text-xs text-gray-500"
      >
        <Loader2 class="h-3.5 w-3.5 animate-spin" />{{ $t("common.loading") }}
      </p>
      <p
        v-if="ensure(scene).error"
        role="alert"
        class="mt-3 rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700"
      >
        {{ ensure(scene).error }}
      </p>
      <div class="mt-4 flex flex-col gap-2 border-t border-gray-100 pt-3.5 sm:flex-row sm:justify-end">
        <Button
          variant="outline"
          size="sm"
          :disabled="ensure(scene).saving"
          @click="clear(scene)"
        >
          <Unlink class="h-3.5 w-3.5" />{{ $t("rateCard.clearBinding") }}
        </Button>
        <Button size="sm" :disabled="ensure(scene).saving" @click="save(scene)">
          <Loader2 v-if="ensure(scene).saving" class="h-3.5 w-3.5 animate-spin" />
          <Save v-else class="h-3.5 w-3.5" />{{ $t("common.save") }}
        </Button>
      </div>
    </article>
  </section>
  <PriceSimulationDialog v-model:open="simulationOpen" :target="simulationTarget" layer="nested" />
</template>
