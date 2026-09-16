import { defineStore } from "pinia";
import { computed, ref } from "vue";
import { normalizeError } from "../utils/error.ts";
import type { ProviderSummaryItem, UpstreamSource } from "../services/types/index.ts";
import {
  buildProviderNameById,
  buildProviderOptions,
  getProviderById as findProviderById,
} from "./summaryViewModel.ts";

// --- Pinia Store Definition ---

export const useProviderStore = defineStore("provider", () => {
  const providers = ref<ProviderSummaryItem[]>([]);
  const sources = ref<UpstreamSource[]>([]);
  const loading = ref(false);
  const error = ref<string | null>(null);
  const balanceConfigurationEpoch = ref(0);
  const lastBalanceConfigurationProviderId = ref<number | null>(null);

  async function fetchProviders() {
    loading.value = true;
    error.value = null;
    try {
      const providerService = await import("../services/providers.ts");
      const data = await providerService.getProviderSummaryList();
      providers.value = data || [];
      return providers.value;
    } catch (err) {
      const normalizedError = normalizeError(err);
      console.error("Failed to fetch global providers:", normalizedError);
      error.value = normalizedError.message;
      throw normalizedError;
    } finally {
      loading.value = false;
    }
  }

  async function fetchProviderSources() {
    try {
      const providerService = await import("../services/providers.ts");
      const details = await providerService.getProviderDetailList();
      sources.value = details.flatMap((item) => item.provider.upstream_sources);
      return sources.value;
    } catch (err) {
      const normalizedError = normalizeError(err);
      console.error("Failed to fetch provider sources:", normalizedError);
      sources.value = [];
      error.value = normalizedError.message;
      throw normalizedError;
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

  return {
    providers,
    sources,
    loading,
    error,
    balanceConfigurationEpoch,
    lastBalanceConfigurationProviderId,
    providerOptions,
    providerNameById,
    getProviderById,
    fetchProviders,
    fetchProviderSources,
    notifyBalanceConfigurationChanged,
  };
});
