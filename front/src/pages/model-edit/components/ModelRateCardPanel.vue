<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { useRouter } from "vue-router";
import { useI18n } from "vue-i18n";
import {
  ArrowRight,
  Copy,
  CreditCard,
  Link2,
  Link2Off,
  Loader2,
  Search,
  Sparkles,
} from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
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
import * as modelService from "@/services/models";
import { copyRateCard, getRateCardList } from "@/services/rateCards";
import type { BillingMode, ModelKind, ModelRateCardSummary, RateCardSummary } from "@/services/types";
import { confirm, toastController } from "@/services/uiFeedback";
import { normalizeError } from "@/utils/error";
import ModelRateCardStatus from "../../model/components/ModelRateCardStatus.vue";
import {
  buildQuickRateCardPayload,
  createCompatibleRateCardSearchController,
  createModelRateCardSearchState,
  createQuickRateCardForm,
  expectedModelRateCardBinding,
  preferredModelCopyVersionId,
} from "../composables/modelRateCardState";

const props = defineProps<{
  modelId: number;
  modelName: string;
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
const quickOpen = ref(false);
const quickForm = reactive(createQuickRateCardForm(props.modelName));
const quickError = ref<string | null>(null);
const copyOpen = ref(false);
const copyName = ref(`${props.modelName} pricing copy`);
const copyError = ref<string | null>(null);
const copyVersionId = computed(() => preferredModelCopyVersionId(props.rateCard));

async function refreshAfterMutation(message: string): Promise<void> {
  toastController.success(message);
  emit("refresh");
  await searchController.run(searchState.query);
}

async function bind(candidate: RateCardSummary): Promise<void> {
  if (mutationLoading.value) return;
  let allowNoEffectiveVersion = false;
  if (!candidate.current_version) {
    const accepted = await confirm({
      title: t("modelRateCard.confirm.noEffectiveTitle"),
      description: t("modelRateCard.confirm.noEffectiveDescription", {
        name: candidate.name,
        currency: candidate.currency_code,
      }),
      confirmText: t("modelRateCard.actions.bindWithoutCurrent"),
    });
    if (!accepted) return;
    allowNoEffectiveVersion = true;
  }
  mutationLoading.value = true;
  mutationError.value = null;
  try {
    await modelService.setModelRateCard(props.modelId, {
      rate_card_id: candidate.id,
      expected_binding: expectedModelRateCardBinding(props.rateCard),
      allow_no_effective_version: allowNoEffectiveVersion,
    });
    await refreshAfterMutation(
      props.rateCard
        ? t("modelRateCard.messages.switched")
        : t("modelRateCard.messages.bound"),
    );
  } catch (error) {
    mutationError.value = normalizeError(error, t("common.unknownError")).message;
  } finally {
    mutationLoading.value = false;
  }
}

async function unbind(): Promise<void> {
  if (!props.rateCard || mutationLoading.value) return;
  if (!(await confirm({
    title: t("modelRateCard.confirm.unbindTitle"),
    description: t("modelRateCard.confirm.unbindDescription", { name: props.rateCard.name }),
    confirmText: t("modelRateCard.actions.unbind"),
  }))) return;
  mutationLoading.value = true;
  mutationError.value = null;
  try {
    await modelService.unbindModelRateCard(props.modelId, {
      expected_binding: expectedModelRateCardBinding(props.rateCard),
    });
    await refreshAfterMutation(t("modelRateCard.messages.unbound"));
  } catch (error) {
    mutationError.value = normalizeError(error, t("common.unknownError")).message;
  } finally {
    mutationLoading.value = false;
  }
}

function openRateCard(rateCardId: number): void {
  void router.push({
    name: "RateCardEdit",
    params: { id: rateCardId },
    query: { returnTo: `/model/edit/${props.modelId}` },
  });
}

function warningLabel(warning: string): string {
  return t(`rateCardPage.warning.${warning}`);
}

async function createCopy(): Promise<void> {
  if (!copyVersionId.value || mutationLoading.value) return;
  if (!copyName.value.trim()) {
    copyError.value = t("rateCardEditPage.metadata.nameRequired");
    return;
  }
  mutationLoading.value = true;
  copyError.value = null;
  try {
    const copied = await copyRateCard({
      source_version_id: copyVersionId.value,
      expected_source_draft_revision: null,
      name: copyName.value.trim(),
      description: null,
    });
    await router.push({
      name: "RateCardEdit",
      params: { id: copied.id },
      query: {
        bindModelId: String(props.modelId),
        returnTo: `/model/edit/${props.modelId}`,
      },
    });
  } catch (error) {
    copyError.value = normalizeError(error, t("common.unknownError")).message;
  } finally {
    mutationLoading.value = false;
  }
}

async function quickCreate(): Promise<void> {
  if (props.modelKind !== "CHAT" || mutationLoading.value) return;
  const built = buildQuickRateCardPayload(
    quickForm,
    expectedModelRateCardBinding(props.rateCard),
  );
  if (!built.ok) {
    quickError.value = `${t(`modelRateCard.quick.fields.${built.field}`)}: ${built.message}`;
    return;
  }
  mutationLoading.value = true;
  quickError.value = null;
  try {
    await modelService.quickCreateModelRateCard(props.modelId, built.payload);
    quickOpen.value = false;
    await refreshAfterMutation(t("modelRateCard.messages.quickCreated"));
  } catch (error) {
    quickError.value = normalizeError(error, t("common.unknownError")).message;
  } finally {
    mutationLoading.value = false;
  }
}

watch(
  () => props.modelKind,
  () => void searchController.run(searchState.query),
);
onMounted(() => void searchController.run());
onBeforeUnmount(() => searchController.stop());
</script>

<template>
  <section class="space-y-5 rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
      <div>
        <div class="flex items-center gap-2">
          <CreditCard class="h-4 w-4 text-gray-500" />
          <h2 class="text-base font-semibold text-gray-900">{{ t("modelRateCard.title") }}</h2>
        </div>
        <p class="mt-1 text-sm leading-6 text-gray-500">
          {{ t(billingMode === "FREE" ? "modelRateCard.descriptionFree" : "modelRateCard.descriptionMetered") }}
        </p>
      </div>
      <div class="grid grid-cols-1 gap-2 sm:flex">
        <Button v-if="rateCard" variant="outline" size="sm" @click="openRateCard(rateCard.rate_card_id)">
          {{ t("modelRateCard.actions.advanced") }}<ArrowRight class="h-4 w-4" />
        </Button>
        <Button v-if="rateCard" variant="outline" size="sm" :disabled="mutationLoading" @click="unbind">
          <Link2Off class="h-4 w-4" />{{ t("modelRateCard.actions.unbind") }}
        </Button>
      </div>
    </div>

    <div class="rounded-lg border border-gray-200 bg-gray-50 p-3">
      <p class="text-xs font-medium uppercase tracking-wide text-gray-500">{{ t("modelRateCard.current") }}</p>
      <ModelRateCardStatus class="mt-2" :rate-card="rateCard" />
      <p v-if="rateCard?.warnings.length" class="mt-2 text-xs text-amber-700">{{ rateCard.warnings.map(warningLabel).join(" · ") }}</p>
    </div>

    <div class="space-y-3 border-t border-gray-100 pt-5">
      <div>
        <h3 class="text-sm font-semibold text-gray-900">{{ t("modelRateCard.search.title") }}</h3>
        <p class="mt-1 text-xs text-gray-500">{{ t("modelRateCard.search.hint", { kind: modelKind }) }}</p>
      </div>
      <div class="relative">
        <Search class="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-gray-400" />
        <Input :model-value="searchState.query" class="pl-9" :aria-label="t('modelRateCard.search.title')" :placeholder="t('modelRateCard.search.placeholder')" @update:model-value="searchController.schedule(String($event))" />
      </div>
      <div v-if="searchState.loading" class="flex items-center gap-2 py-4 text-sm text-gray-500"><Loader2 class="h-4 w-4 animate-spin" />{{ t("modelRateCard.search.loading") }}</div>
      <p v-else-if="searchState.error" role="alert" class="rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-700">{{ searchState.error }}</p>
      <p v-else-if="!searchState.items.length" class="rounded-lg border border-dashed border-gray-200 py-6 text-center text-sm text-gray-500">{{ t("modelRateCard.search.empty") }}</p>
      <div v-else class="grid grid-cols-1 gap-2 lg:grid-cols-2">
        <article v-for="candidate in searchState.items" :key="candidate.id" class="flex flex-col gap-3 rounded-lg border border-gray-200 p-3 sm:flex-row sm:items-center sm:justify-between">
          <div class="min-w-0">
            <p class="truncate text-sm font-medium text-gray-900">{{ candidate.name }}</p>
            <div class="mt-1 flex flex-wrap gap-1.5"><Badge variant="outline">{{ candidate.currency_code }}</Badge><Badge v-if="candidate.current_version" variant="secondary">{{ t("modelRateCard.search.currentVersion", { version: candidate.current_version.version_number }) }}</Badge><Badge v-else variant="outline" class="border-amber-300 text-amber-700">{{ t("modelRateCard.search.noCurrent") }}</Badge></div>
          </div>
          <Button size="sm" :disabled="mutationLoading || candidate.id === rateCard?.rate_card_id" @click="bind(candidate)"><Link2 class="h-4 w-4" />{{ rateCard ? t("modelRateCard.actions.switch") : t("modelRateCard.actions.bind") }}</Button>
        </article>
      </div>
    </div>

    <p v-if="mutationError" role="alert" class="rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-700">{{ mutationError }}</p>

    <div class="grid grid-cols-1 gap-3 border-t border-gray-100 pt-5 sm:grid-cols-2">
      <div class="rounded-lg border border-gray-200 p-3">
        <h3 class="text-sm font-semibold text-gray-900">{{ t("modelRateCard.copy.title") }}</h3>
        <p class="mt-1 text-xs leading-5 text-gray-500">{{ t("modelRateCard.copy.hint") }}</p>
        <Button class="mt-3 w-full" variant="outline" :disabled="!copyVersionId" @click="copyOpen = !copyOpen"><Copy class="h-4 w-4" />{{ t("modelRateCard.actions.copy") }}</Button>
      </div>
      <div v-if="modelKind === 'CHAT'" class="rounded-lg border border-gray-200 p-3">
        <h3 class="text-sm font-semibold text-gray-900">{{ t("modelRateCard.quick.title") }}</h3>
        <p class="mt-1 text-xs leading-5 text-gray-500">{{ t("modelRateCard.quick.hint") }}</p>
        <Button class="mt-3 w-full" variant="outline" @click="quickOpen = !quickOpen"><Sparkles class="h-4 w-4" />{{ t("modelRateCard.actions.quickCreate") }}</Button>
      </div>
    </div>

    <div v-if="copyOpen" class="space-y-3 rounded-lg border border-gray-300 bg-gray-50 p-3">
      <Label for="model-rate-card-copy-name">{{ t("modelRateCard.copy.name") }}</Label>
      <Input id="model-rate-card-copy-name" v-model="copyName" />
      <p v-if="copyError" role="alert" class="text-sm text-red-700">{{ copyError }}</p>
      <div class="flex flex-col gap-2 sm:flex-row sm:justify-end"><Button variant="ghost" @click="copyOpen = false">{{ t("common.cancel") }}</Button><Button :disabled="mutationLoading" @click="createCopy">{{ t("modelRateCard.copy.createAndEdit") }}</Button></div>
    </div>

    <div v-if="quickOpen && modelKind === 'CHAT'" class="space-y-4 rounded-lg border border-gray-300 bg-gray-50 p-3 sm:p-4">
      <div><h3 class="text-sm font-semibold text-gray-900">{{ t("modelRateCard.quick.formTitle") }}</h3><p class="mt-1 text-xs text-gray-500">{{ t("modelRateCard.quick.atomicHint") }}</p></div>
      <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div><Label for="quick-rate-name">{{ t("modelRateCard.quick.fields.name") }}</Label><Input id="quick-rate-name" v-model="quickForm.name" class="mt-1.5" /></div>
        <div><Label for="quick-rate-currency">{{ t("modelRateCard.quick.fields.currency") }}</Label><Select v-model="quickForm.currency"><SelectTrigger id="quick-rate-currency" class="mt-1.5 w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="USD">USD</SelectItem><SelectItem value="CNY">CNY</SelectItem></SelectContent></Select></div>
        <div><Label for="quick-rate-input">{{ t("modelRateCard.quick.fields.uncachedInput") }}</Label><Input id="quick-rate-input" v-model="quickForm.uncachedInput" class="mt-1.5" inputmode="decimal" /></div>
        <div><Label for="quick-rate-output">{{ t("modelRateCard.quick.fields.output") }}</Label><Input id="quick-rate-output" v-model="quickForm.output" class="mt-1.5" inputmode="decimal" /></div>
        <div><Label for="quick-rate-cache-write">{{ t("modelRateCard.quick.fields.cacheWrite") }}</Label><Input id="quick-rate-cache-write" v-model="quickForm.cacheWrite" class="mt-1.5" inputmode="decimal" /></div>
        <div><Label for="quick-rate-cache-read">{{ t("modelRateCard.quick.fields.cacheRead") }}</Label><Input id="quick-rate-cache-read" v-model="quickForm.cacheRead" class="mt-1.5" inputmode="decimal" /></div>
      </div>
      <div><Label for="quick-rate-description">{{ t("modelRateCard.quick.fields.description") }}</Label><Input id="quick-rate-description" v-model="quickForm.description" class="mt-1.5" /></div>
      <p v-if="quickError" role="alert" class="text-sm text-red-700">{{ quickError }}</p>
      <div class="flex flex-col gap-2 sm:flex-row sm:justify-end"><Button variant="ghost" @click="quickOpen = false">{{ t("common.cancel") }}</Button><Button :disabled="mutationLoading" @click="quickCreate"><Sparkles class="h-4 w-4" />{{ t("modelRateCard.quick.submit") }}</Button></div>
    </div>
  </section>
</template>
