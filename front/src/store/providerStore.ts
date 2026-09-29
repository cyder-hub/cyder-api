import { defineStore } from "pinia";
import { computed, ref } from "vue";
import { normalizeError } from "../utils/error.ts";
import type { ProviderSummaryItem } from "../services/types/index.ts";
import { currentAccountGeneration } from "../services/accountScope.ts";
import {
  buildProviderNameById,
  buildProviderOptions,
  getProviderById as findProviderById,
} from "./summaryViewModel.ts";

// --- Pinia Store Definition ---

export const useProviderStore = defineStore("provider", () => {
  const providers = ref<ProviderSummaryItem[]>([]);
  const loading = ref(false);
  const error = ref<string | null>(null);
  const balanceConfigurationEpoch = ref(0);
  const lastBalanceConfigurationProviderId = ref<number | null>(null);

  async function fetchProviders() {
    const generation = currentAccountGeneration();
    loading.value = true;
    error.value = null;
    try {
      const providerService = await import("../services/providers.ts");
      const data = await providerService.getProviderSummaryList();
      if (generation === currentAccountGeneration()) providers.value = data || [];
      return providers.value;
    } catch (err) {
      const normalizedError = normalizeError(err);
      console.error("Failed to fetch global providers:", normalizedError);
      if (generation === currentAccountGeneration()) error.value = normalizedError.message;
      throw normalizedError;
    } finally {
      if (generation === currentAccountGeneration()) loading.value = false;
    }
  }

  const providerOptions = computed(() =>
    buildProviderOptions(providers.value),
  );

  const providerNameById = computed(() => {
    return buildProviderNameById(providers.value);
  });

  const getProviderById = (providerId: number | string | null | undefined) =>
    findProviderById(providers.value, providerId);

  function notifyBalanceConfigurationChanged(providerId: number) {
    lastBalanceConfigurationProviderId.value = providerId;
    balanceConfigurationEpoch.value += 1;
  }

  function clearSession() {
    providers.value = [];
    loading.value = false;
    error.value = null;
    balanceConfigurationEpoch.value = 0;
    lastBalanceConfigurationProviderId.value = null;
  }

  return {
    providers,
    loading,
    error,
    balanceConfigurationEpoch,
    lastBalanceConfigurationProviderId,
    providerOptions,
    providerNameById,
    getProviderById,
    fetchProviders,
    notifyBalanceConfigurationChanged,
    clearSession,
  };
});
