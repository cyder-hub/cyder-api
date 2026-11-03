<script setup lang="ts">
import { computed, ref } from "vue";
import { storeToRefs } from "pinia";
import { useRouter } from "vue-router";
import { RouteName } from "@/router/route-names";
import { Inbox, Loader2, Plus, WalletCards } from "lucide-vue-next";
import { useI18n } from "vue-i18n";

import HelpHint from "@/components/HelpHint.vue";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import CatalogViewTabs from "@/components/catalog/CatalogViewTabs.vue";
import { Button } from "@/components/ui/button";
import ProviderCards from "./components/ProviderCards.vue";
import { allowanceAvailabilityKey, supportsAllowanceQuery } from "./composables/providerAllowancePresentation";
import ProviderBalanceDetails from "./components/ProviderBalanceDetails.vue";
import ProviderTable from "./components/ProviderTable.vue";
import { useProviderList } from "./composables/useProviderList";
import type { ProviderSummaryItem } from "@/services/types";
import { useProviderBalanceStore } from "@/store/providerBalanceStore";
import { formatTimestamp } from "@/utils/datetime";
import { deleteProvider } from "@/services/providers";
import { confirm, toastController } from "@/services/uiFeedback";

const router = useRouter();
const { t, locale } = useI18n();
const balanceStore = useProviderBalanceStore();
const {
  itemsByProviderId: balances,
  batchCompletedAt,
  loading: balanceLoading,
  error: balanceError,
} = storeToRefs(balanceStore);
const balanceDetailsOpen = ref(false);
const balanceDetailsProviderId = ref<number | null>(null);
const deletingProviderId = ref<number | null>(null);

const {
  providers,
  isLoading,
  error,
  providerRuntimeLevelMap,
  runtimeLevelLabel,
  runtimeBadgeClass,
  providerStateLabel,
  providerStateClass,
  loadData,
} = useProviderList();

const openProviderDetail = (provider: ProviderSummaryItem) => {
  void router.push({ name: RouteName.ProviderDetail, params: { id: provider.id } });
};

const openProviderEdit = (provider: ProviderSummaryItem) => {
  void router.push({ name: RouteName.ProviderEdit, params: { id: provider.id } });
};

const openProviderRecords = (provider: ProviderSummaryItem) => {
  void router.push({ name: RouteName.Record, query: { provider_id: String(provider.id) } });
};

const selectedBalanceProvider = computed(() =>
  providers.value.find((provider) => provider.id === balanceDetailsProviderId.value),
);

const selectedBalanceItem = computed(() => {
  const providerId = balanceDetailsProviderId.value;
  return providerId === null ? null : (balances.value[providerId] ?? null);
});

const formattedBalanceCompletedAt = computed(() =>
  formatTimestamp(batchCompletedAt.value, locale.value),
);

const openBalanceDetails = (provider: ProviderSummaryItem) => {
  if (!supportsAllowanceQuery(provider)) return;
  balanceDetailsProviderId.value = provider.id;
  balanceDetailsOpen.value = true;
};

const queryBalances = () => {
  void balanceStore.queryBalances();
};

const removeProvider = async (provider: ProviderSummaryItem) => {
  if (deletingProviderId.value !== null) return;
  const approved = await confirm({
    title: t("lifecycle.deleteProvider.title", { name: provider.name }),
    description: t("lifecycle.deleteProvider.description"),
    confirmText: t("common.delete"),
  });
  if (!approved) return;
  deletingProviderId.value = provider.id;
  try {
    await deleteProvider(provider.id);
    balanceStore.invalidateProvider(provider.id);
    await loadData();
    toastController.success(t("providerPage.deleteSuccess", { name: provider.name }));
  } catch (error) {
    toastController.error(t("providerPage.deleteFailed", {
      error: error instanceof Error ? error.message : t("common.unknownError"),
    }));
  } finally {
    deletingProviderId.value = null;
  }
};

</script>

<template>
  <CrudPageLayout
    :title="$t('providerPage.title')"
    :loading="isLoading"
    :error="error"
    :empty="!providers.length"
    state-mode="inline"
    page-class="app-page--fill"
    shell-class="app-page-shell--fill"
    content-class="app-section--fill"
  >
    <template #navigation>
      <CatalogViewTabs model-value="providers" />
    </template>
    <template #actions>
      <div class="flex w-full flex-col gap-2 sm:w-auto sm:flex-row">
        <Button
          variant="outline"
          class="w-full sm:w-auto"
          :disabled="balanceLoading"
          @click="queryBalances"
        >
          <Loader2 v-if="balanceLoading" class="animate-spin" />
          <WalletCards v-else />
          {{ t(balanceLoading ? "providerPage.balance.querying" : "providerPage.balance.query") }}
        </Button>
        <HelpHint v-if="formattedBalanceCompletedAt" :label="t('providerPage.table.balance')" :content="t('providerPage.balance.lastUpdated', { time: formattedBalanceCompletedAt })" />
        <Button variant="default" class="w-full sm:w-auto" @click="router.push({ name: RouteName.ProviderNew })">
          <Plus />
          {{ $t("providerPage.addProvider") }}
        </Button>
      </div>
    </template>

    <template #loading>
      <div class="flex items-center justify-center py-16 text-gray-400">
        <Loader2 class="mr-2 h-5 w-5 animate-spin" />
        <span class="text-sm">{{ $t("providerPage.loading") }}</span>
      </div>
    </template>

    <template #error="{ error: pageError }">
      <div class="rounded-xl border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-600">
        {{ pageError }}
      </div>
    </template>

    <template #empty>
      <div class="flex flex-col items-center justify-center py-20 text-gray-500">
        <Inbox class="mb-3 h-10 w-10 stroke-1 text-gray-400" />
        <p class="text-sm font-medium">{{ $t("providerPage.noData") }}</p>
      </div>
    </template>

    <template v-if="!isLoading && !error && providers.length">
      <div
        v-if="balanceError"
        class="flex flex-wrap items-center gap-2 text-xs"
        aria-live="polite"
      >
        <p v-if="balanceError" role="alert" class="text-red-700">
          {{ t("providerPage.balance.loadFailed") }}
        </p>
      </div>

      <ProviderCards
        class="md:hidden"
        :providers="providers"
        :runtime-levels="providerRuntimeLevelMap"
        :provider-state-label="providerStateLabel"
        :provider-state-class="providerStateClass"
        :runtime-level-label="runtimeLevelLabel"
        :runtime-badge-class="runtimeBadgeClass"
        :balances="balances"
        :balance-loading="balanceLoading"
        :deleting-provider-id="deletingProviderId"
        @view="openProviderDetail"
        @edit="openProviderEdit"
        @records="openProviderRecords"
        @balance-details="openBalanceDetails"
        @delete="removeProvider"
      />

      <ProviderTable
        class="hidden md:block"
        :providers="providers"
        :runtime-levels="providerRuntimeLevelMap"
        :provider-state-label="providerStateLabel"
        :provider-state-class="providerStateClass"
        :runtime-level-label="runtimeLevelLabel"
        :runtime-badge-class="runtimeBadgeClass"
        :balances="balances"
        :balance-loading="balanceLoading"
        :deleting-provider-id="deletingProviderId"
        @view="openProviderDetail"
        @edit="openProviderEdit"
        @records="openProviderRecords"
        @balance-details="openBalanceDetails"
        @delete="removeProvider"
      />
    </template>

    <template #modals>
      <ProviderBalanceDetails
        v-model:open="balanceDetailsOpen"
        :provider-name="selectedBalanceProvider?.name ?? ''"
        :provider-id="balanceDetailsProviderId"
        :availability-key="selectedBalanceProvider ? allowanceAvailabilityKey(selectedBalanceProvider) : undefined"
        :item="selectedBalanceItem"
      />
    </template>
  </CrudPageLayout>
</template>
