<script setup lang="ts">
import { computed, ref } from "vue";
import { storeToRefs } from "pinia";
import { useRouter } from "vue-router";
import { RouteName } from "@/router/route-names";
import { Inbox, Loader2, Plus, RotateCcw, Search, WalletCards, X } from "lucide-vue-next";
import { useI18n } from "vue-i18n";

import HelpHint from "@/components/HelpHint.vue";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import CatalogViewTabs from "@/components/catalog/CatalogViewTabs.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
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
const searchQuery = ref("");
const statusFilter = ref<"all" | "enabled" | "disabled">("all");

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

const isInitialLoading = computed(() => isLoading.value && !providers.value.length);

const hasActiveFilters = computed(
  () => searchQuery.value.trim().length > 0 || statusFilter.value !== "all",
);

const filteredProviders = computed(() => {
  const query = searchQuery.value.trim().toLowerCase();
  return providers.value.filter((provider) => {
    if (statusFilter.value === "enabled" && !provider.is_enabled) return false;
    if (statusFilter.value === "disabled" && provider.is_enabled) return false;
    if (!query) return true;
    const channelLabel = t(`providerEditPage.channel.types.${provider.channel_type}`).toLowerCase();
    return (
      provider.name.toLowerCase().includes(query) ||
      provider.provider_key.toLowerCase().includes(query) ||
      provider.channel_type.toLowerCase().includes(query) ||
      channelLabel.includes(query)
    );
  });
});

const resetFilters = () => {
  searchQuery.value = "";
  statusFilter.value = "all";
};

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
    :loading="isInitialLoading"
    :error="error"
    :empty="!isInitialLoading && !providers.length"
    state-mode="inline"
    page-class="app-page--fill"
    shell-class="app-page-shell--fill"
    content-class="app-section--fill"
  >
    <template #navigation>
      <CatalogViewTabs model-value="providers">
        <template #actions>
          <div class="flex w-full flex-col gap-2 sm:w-auto sm:flex-row sm:items-center">
            <div class="flex items-center gap-1.5">
              <Button
                variant="outline"
                class="min-w-0 flex-1 sm:flex-none"
                :disabled="balanceLoading"
                @click="queryBalances"
              >
                <Loader2 v-if="balanceLoading" class="animate-spin" />
                <WalletCards v-else />
                {{ t(balanceLoading ? "providerPage.balance.querying" : "providerPage.balance.query") }}
              </Button>
              <HelpHint v-if="formattedBalanceCompletedAt" :label="t('providerPage.table.balance')" :content="t('providerPage.balance.lastUpdated', { time: formattedBalanceCompletedAt })" />
            </div>
            <Button variant="default" class="w-full sm:w-auto" @click="router.push({ name: RouteName.ProviderNew })">
              <Plus />
              {{ $t("providerPage.addProvider") }}
            </Button>
          </div>
        </template>
      </CatalogViewTabs>
    </template>

    <template #loading>
      <div class="overflow-hidden rounded-xl border border-gray-200/80 bg-white">
        <div class="grid grid-cols-6 gap-4 border-b border-gray-200/80 bg-gray-50/80 px-4 py-3">
          <Skeleton class="h-3.5 w-20" />
          <Skeleton class="h-3.5 w-20" />
          <Skeleton class="h-3.5 w-16" />
          <Skeleton class="h-3.5 w-20" />
          <Skeleton class="h-3.5 w-16" />
          <Skeleton class="ml-auto h-3.5 w-16" />
        </div>
        <div class="divide-y divide-gray-100">
          <div v-for="i in 6" :key="i" class="grid grid-cols-6 items-center gap-4 px-4 py-3.5">
            <Skeleton class="h-4 w-32" />
            <Skeleton class="h-3.5 w-24" />
            <Skeleton class="h-5 w-24 rounded-md" />
            <Skeleton class="h-4 w-20" />
            <Skeleton class="h-5 w-16 rounded-full" />
            <Skeleton class="ml-auto h-7 w-24" />
          </div>
        </div>
      </div>
    </template>

    <template #error="{ error: pageError }">
      <div class="rounded-xl border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-600">
        {{ pageError }}
      </div>
    </template>

    <template #empty>
      <div class="flex flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 bg-white py-20 text-gray-500">
        <Inbox class="mb-3 h-10 w-10 stroke-1 text-gray-400" />
        <p class="text-sm font-medium">{{ $t("providerPage.noData") }}</p>
      </div>
    </template>

    <div
      v-if="providers.length"
      class="rounded-xl border border-gray-200/80 bg-white p-3"
    >
      <div class="flex flex-col gap-2.5 sm:flex-row sm:items-center">
        <div class="relative min-w-0 flex-1">
          <Search class="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 text-gray-400" />
          <Input
            v-model="searchQuery"
            :placeholder="$t('providerPage.searchPlaceholder')"
            class="h-9 bg-gray-50/50 pl-8.5 pr-8 text-sm focus-visible:bg-white"
          />
          <Button
            v-if="searchQuery"
            type="button"
            variant="ghost"
            size="icon-sm"
            class="absolute top-1/2 right-1 h-7 w-7 min-h-0 -translate-y-1/2 text-gray-400 hover:text-gray-700 sm:h-7 sm:w-7"
            :aria-label="$t('common.clear')"
            @click="searchQuery = ''"
          >
            <X class="h-3.5 w-3.5" />
          </Button>
        </div>
        <div class="flex flex-wrap items-center gap-2">
          <Select v-model="statusFilter">
            <SelectTrigger class="h-9 w-full bg-gray-50/50 text-sm sm:w-36">
              <SelectValue :placeholder="$t('providerPage.filters.status')" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">{{ $t("providerPage.filters.allStatuses") }}</SelectItem>
              <SelectItem value="enabled">{{ $t("providerPage.state.enabled") }}</SelectItem>
              <SelectItem value="disabled">{{ $t("providerPage.state.disabled") }}</SelectItem>
            </SelectContent>
          </Select>
          <Button
            v-if="hasActiveFilters"
            type="button"
            variant="ghost"
            size="sm"
            class="h-9 gap-1.5 text-xs text-gray-600 hover:text-gray-900"
            @click="resetFilters"
          >
            <RotateCcw class="h-3.5 w-3.5" />
            {{ $t("providerPage.filters.reset") }}
          </Button>
          <span class="ml-auto hidden text-xs tabular-nums text-gray-500 sm:inline">
            {{ $t("providerPage.summaryCount", { shown: filteredProviders.length, total: providers.length }) }}
          </span>
        </div>
      </div>
    </div>

    <template v-if="!isInitialLoading && !error && providers.length">
      <div
        v-if="balanceError"
        class="flex flex-wrap items-center gap-2 rounded-lg border border-red-200/80 bg-red-50/70 px-3 py-2 text-xs"
        aria-live="polite"
      >
        <p role="alert" class="text-red-700">
          {{ t("providerPage.balance.loadFailed") }}
        </p>
      </div>

      <div
        v-if="!filteredProviders.length"
        class="flex flex-col items-center justify-center gap-3 rounded-xl border border-dashed border-gray-200 bg-white py-16 text-gray-500"
      >
        <Inbox class="h-9 w-9 stroke-1 text-gray-400" />
        <p class="text-sm font-medium">{{ $t("providerPage.noSearchResults") }}</p>
        <Button variant="outline" size="sm" @click="resetFilters">
          <RotateCcw class="h-3.5 w-3.5" />
          {{ $t("providerPage.filters.reset") }}
        </Button>
      </div>

      <template v-else>
        <ProviderCards
          class="md:hidden"
          :class="{ 'opacity-60 transition-opacity': isLoading }"
          :providers="filteredProviders"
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
          :class="{ 'opacity-60 transition-opacity': isLoading }"
          :providers="filteredProviders"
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
