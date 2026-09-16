<script setup lang="ts">
import { computed, ref } from "vue";
import { storeToRefs } from "pinia";
import { useRouter } from "vue-router";
import { Inbox, Loader2, Plus, WalletCards } from "lucide-vue-next";
import { useI18n } from "vue-i18n";

import CrudPageLayout from "@/components/CrudPageLayout.vue";
import CatalogViewTabs from "@/components/catalog/CatalogViewTabs.vue";
import { Button } from "@/components/ui/button";
import ProviderCards from "./components/ProviderCards.vue";
import ProviderBalanceDetails from "./components/ProviderBalanceDetails.vue";
import ProviderTable from "./components/ProviderTable.vue";
import { useProviderList } from "./composables/useProviderList";
import type { ProviderSummaryItem } from "@/services/types";
import LifecycleImpactDialog from "@/components/lifecycle/LifecycleImpactDialog.vue";
import { useProviderBalanceStore } from "@/store/providerBalanceStore";
import { formatTimestamp } from "@/utils/datetime";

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

const {
  providers,
  sourcesByProviderId,
  isLoading,
  error,
  providerRuntimeLevelMap,
  runtimeLevelLabel,
  runtimeBadgeClass,
  providerStateLabel,
  providerStateClass,
  deleteProvider,
  lifecycle,
} = useProviderList();

const openProviderEdit = (provider: ProviderSummaryItem) => {
  void router.push(`/provider/edit/${provider.id}`);
};

const openProviderSources = (provider: ProviderSummaryItem) => {
  void router.push({ path: `/provider/edit/${provider.id}`, query: { tab: "sources" } });
};

const openProviderRecords = (provider: ProviderSummaryItem) => {
  void router.push({ path: "/record", query: { provider_id: String(provider.id) } });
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
  balanceDetailsProviderId.value = provider.id;
  balanceDetailsOpen.value = true;
};

const queryBalances = () => {
  void balanceStore.queryBalances();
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
    content-class="app-section--fill space-y-4"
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
        <Button variant="default" class="w-full sm:w-auto" @click="router.push('/provider/new')">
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
        v-if="balanceError || formattedBalanceCompletedAt"
        class="flex flex-col gap-1 rounded-lg border bg-muted/30 px-3 py-2 text-xs sm:flex-row sm:items-center sm:justify-between"
        aria-live="polite"
      >
        <p v-if="formattedBalanceCompletedAt" class="text-muted-foreground">
          {{ t("providerPage.balance.lastUpdated", { time: formattedBalanceCompletedAt }) }}
        </p>
        <p v-if="balanceError" role="alert" class="text-red-700">
          {{ t("providerPage.balance.loadFailed") }}
        </p>
      </div>

      <ProviderCards
        class="md:hidden"
        :providers="providers"
        :runtime-levels="providerRuntimeLevelMap"
        :sources-by-provider-id="sourcesByProviderId"
        :provider-state-label="providerStateLabel"
        :provider-state-class="providerStateClass"
        :runtime-level-label="runtimeLevelLabel"
        :runtime-badge-class="runtimeBadgeClass"
        :balances="balances"
        :balance-loading="balanceLoading"
        @edit="openProviderEdit"
        @sources="openProviderSources"
        @records="openProviderRecords"
        @delete="deleteProvider"
        @balance-details="openBalanceDetails"
      />

      <ProviderTable
        class="hidden md:block"
        :providers="providers"
        :runtime-levels="providerRuntimeLevelMap"
        :sources-by-provider-id="sourcesByProviderId"
        :provider-state-label="providerStateLabel"
        :provider-state-class="providerStateClass"
        :runtime-level-label="runtimeLevelLabel"
        :runtime-badge-class="runtimeBadgeClass"
        :balances="balances"
        :balance-loading="balanceLoading"
        @edit="openProviderEdit"
        @sources="openProviderSources"
        @records="openProviderRecords"
        @delete="deleteProvider"
        @balance-details="openBalanceDetails"
      />
    </template>

    <template #modals>
      <LifecycleImpactDialog
        :open="lifecycle.open.value"
        :title="lifecycle.intent.value?.title ?? ''"
        :description="lifecycle.intent.value?.description ?? ''"
        :confirm-label="lifecycle.intent.value?.confirmLabel ?? ''"
        :preview="lifecycle.mutation.preview.value"
        :phase="lifecycle.mutation.phase.value"
        :error="lifecycle.mutation.error.value"
        :committed-runtime-failure="lifecycle.mutation.committedRuntimeFailure.value"
        :refresh-error="lifecycle.mutation.refreshError.value"
        danger
        @cancel="lifecycle.close"
        @confirm="lifecycle.confirm"
        @repreview="lifecycle.repreview"
      />
      <ProviderBalanceDetails
        v-model:open="balanceDetailsOpen"
        :provider-name="selectedBalanceProvider?.name ?? ''"
        :item="selectedBalanceItem"
      />
    </template>
  </CrudPageLayout>
</template>
