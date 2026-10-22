<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute } from "vue-router";
import { Database, Download, Plus } from "lucide-vue-next";

import PageHeader from "@/components/PageHeader.vue";
import { Button } from "@/components/ui/button";
import { toastController } from "@/services/uiFeedback";
import type { FxRefreshOutcome, ManualFxRatePayload } from "@/services/types";
import {
  committedFxSourceRevision, getFxHttpErrorCode,
  safeFxProviderErrorKey,
} from "./composables/fxRateState";
import { useFxRateData } from "./composables/useFxRateData";
import FxFactList from "./components/FxFactList.vue";
import FxCurrentRatesPanel from "./components/FxCurrentRatesPanel.vue";
import FxManualRateDialog from "./components/FxManualRateDialog.vue";
import FxStatusBanner from "./components/FxStatusBanner.vue";

const { t } = useI18n();
const props = withDefaults(defineProps<{ embedded?: boolean }>(), { embedded: false });
const route = useRoute();
const state = useFxRateData();
const showManual = ref(false);
const mutationBusy = ref(false);
const manualIntentResetToken = ref(0);
const sourceEnabled = computed(
  () => state.status.value?.automatic_enabled ?? false,
);
const targetFactId = computed(() => {
  const raw = Array.isArray(route.query.fact_id)
    ? route.query.fact_id[0]
    : route.query.fact_id;
  if (typeof raw !== "string" || !/^[1-9]\d*$/.test(raw)) return null;
  const parsed = Number(raw);
  return Number.isSafeInteger(parsed) ? parsed : null;
});
let mounted = false;
let deepLinkGeneration = 0;

async function revealTargetFact(reload: boolean) {
  const generation = ++deepLinkGeneration;
  if (reload) await state.loadAll();
  const factId = targetFactId.value;
  if (factId === null) return;
  try {
    await state.ensureFactVisible(factId);
  } catch {
    return;
  }
  await nextTick();
  if (generation !== deepLinkGeneration) return;
  const target = Array.from(
    document.querySelectorAll<HTMLElement>(`[data-fx-fact-id="${factId}"]`),
  ).find((element) => element.getClientRects().length > 0);
  target?.scrollIntoView({ block: "center" });
}

function safeMutationError(error: unknown): string {
  if (committedFxSourceRevision(error) !== null) return t("fxRatePage.errors.sourceSavedFollowupFailed");
  switch (getFxHttpErrorCode(error)) {
    case 1522:
      return t("fxRatePage.errors.validation");
    case 1524:
      return t("fxRatePage.errors.conflictReloaded");
    case 1525:
      return t("fxRatePage.errors.refreshInProgress");
    case 1526:
      return t("fxRatePage.errors.unavailable");
    default:
      return t("fxRatePage.errors.unknown");
  }
}

function outcomeMessage(
  outcome: FxRefreshOutcome,
  errorCode: string | null,
) {
  if (outcome === "DISABLED") return t("fxRatePage.automatic.disabledSuccess");
  if (outcome === "DISCARDED") return t("fxRatePage.automatic.discarded");
  if (outcome === "UNCHANGED") return t("fxRatePage.automatic.unchanged");
  if (outcome === "SUCCEEDED") return t("fxRatePage.automatic.refreshSuccess");
  const key = safeFxProviderErrorKey(errorCode);
  return t("fxRatePage.automatic.refreshFailed", {
    error: key ? t(key) : t("fxRatePage.providerErrors.UNKNOWN"),
  });
}

async function configureAutomatic(enabled: boolean) {
  mutationBusy.value = true;
  try {
    const result = await state.configureAutomatic(enabled);
    const message = outcomeMessage(result.outcome, result.error_code);
    if (result.outcome === "FAILED") toastController.warn(message);
    else toastController.success(message);
  } catch (error: unknown) {
    toastController.error(safeMutationError(error));
  } finally {
    mutationBusy.value = false;
  }
}

async function refreshAutomatic() {
  mutationBusy.value = true;
  try {
    const result = await state.refresh();
    const message = outcomeMessage(result.outcome, result.error_code);
    if (result.outcome === "FAILED") toastController.warn(message);
    else if (result.outcome === "DISABLED") toastController.warn(message);
    else toastController.success(message);
  } catch (error: unknown) {
    toastController.error(safeMutationError(error));
  } finally {
    mutationBusy.value = false;
  }
}

async function recordManual(payload: ManualFxRatePayload) {
  mutationBusy.value = true;
  try {
    const result = await state.recordManual(payload);
    showManual.value = false;
    toastController.success(
      result.created
        ? t("fxRatePage.manual.success")
        : t("fxRatePage.manual.replayed"),
    );
  } catch (error: unknown) {
    if (getFxHttpErrorCode(error) === 1524) manualIntentResetToken.value += 1;
    toastController.error(safeMutationError(error));
  } finally {
    mutationBusy.value = false;
  }
}

onMounted(() => {
  mounted = true;
  void revealTargetFact(true);
});

watch(targetFactId, () => {
  if (mounted) void revealTargetFact(false);
});
</script>

<template>
  <div :class="props.embedded ? 'min-w-0' : 'app-page'">
    <div :class="props.embedded ? 'flex min-w-0 flex-col gap-4' : 'app-page-shell'">
      <PageHeader v-if="!props.embedded" :title="t('fxRatePage.title')">
        <template #actions>
          <Button class="w-full sm:w-auto" :disabled="!state.status.value || mutationBusy" @click="showManual = true">
            <Plus />
            {{ t("fxRatePage.manual.action") }}
          </Button>
        </template>
      </PageHeader>

      <div v-else class="flex justify-end">
        <Button size="sm" :disabled="!state.status.value || mutationBusy" @click="showManual = true">
          <Plus />
          {{ t("fxRatePage.manual.action") }}
        </Button>
      </div>

      <FxCurrentRatesPanel
        :rates="state.currentRates.value"
        :loading="state.currentLoading.value"
        :error="state.currentError.value"
        @retry="revealTargetFact(true)"
      />

      <FxStatusBanner
        :status="state.status.value"
        :latest-fact="state.latestFact.value"
        :loading="state.statusLoading.value"
        :error="state.statusError.value"
        @reload="revealTargetFact(true)"
      />

      <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-6">
        <div class="flex flex-col gap-4 sm:flex-row sm:items-start sm:justify-between">
          <div class="flex gap-3">
            <div class="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-gray-100"><Database class="h-4 w-4 text-gray-600" /></div>
            <div>
              <div class="flex flex-wrap items-center gap-2">
                <h2 class="text-sm font-semibold text-gray-900">{{ t("fxRatePage.automatic.title") }}</h2>
                <span class="rounded-md bg-gray-100 px-2 py-0.5 text-xs font-medium text-gray-700">ECB</span>
              </div>
              <p class="mt-1 max-w-2xl text-xs leading-5 text-gray-500">{{ t("fxRatePage.automatic.description") }}</p>
            </div>
          </div>
          <div class="flex w-full flex-col gap-2 sm:w-auto sm:flex-row">
            <Button variant="outline" class="w-full sm:w-auto" :disabled="mutationBusy || !state.status.value || !sourceEnabled" @click="refreshAutomatic">
              <Download class="mr-1.5 h-4 w-4" />
              {{ t("fxRatePage.automatic.refresh") }}
            </Button>
            <Button :variant="sourceEnabled ? 'destructive' : 'default'" class="w-full sm:w-auto" :disabled="mutationBusy || !state.status.value" @click="configureAutomatic(!sourceEnabled)">
              {{ sourceEnabled ? t("fxRatePage.automatic.disable") : t("fxRatePage.automatic.enable") }}
            </Button>
          </div>
        </div>
      </section>


      <FxFactList
        :facts="state.facts.value"
        :loading="state.factsLoading.value"
        :error="state.factsError.value"
        :has-more="state.nextCursor.value !== null"
        :target-fact-id="targetFactId"
        @reload="revealTargetFact(true)"
        @load-more="state.loadFacts(true)"
      />
    </div>

    <FxManualRateDialog
      v-model:open="showManual"
      :busy="mutationBusy"
      :status="state.status.value"
      :intent-reset-token="manualIntentResetToken"
      @submit="recordManual"
    />
  </div>
</template>
