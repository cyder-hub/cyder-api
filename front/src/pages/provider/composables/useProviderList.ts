import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";

import { toastController } from "@/services/uiFeedback";
import { normalizeError } from "@/utils/error";
import * as providerRuntimeService from "@/services/providerRuntime";
import * as providerService from "@/services/providers";
import { useProviderStore } from "@/store/providerStore";
import { useProviderBalanceStore } from "@/store/providerBalanceStore";
import type { ProviderRuntimeLevel, ProviderSummaryItem, UpstreamSource } from "@/services/types";
import type { ProviderRuntimeLevelMap, ProviderSummaryCard } from "../types";
import { aggregateProviderRuntimeLevels } from "./providerRuntimeAggregation";
import { useLifecycleDialog } from "@/composables/useLifecycleDialog";
import { useLifecycleStoreRefresh } from "@/composables/useLifecycleStoreRefresh";

export function useProviderList() {
  const { t } = useI18n();
  const store = useProviderStore();
  const providerBalanceStore = useProviderBalanceStore();
  const { refreshLifecycleStores } = useLifecycleStoreRefresh();
  const lifecycle = useLifecycleDialog(refreshLifecycleStores);

  const isLoading = ref(true);
  const error = ref<string | null>(null);
  const providerRuntimeLevelMap = ref<ProviderRuntimeLevelMap>({});

  const providers = computed(() => store.providers);
  const sourcesByProviderId = computed(() => {
    const result = new Map<number, UpstreamSource[]>();
    for (const source of store.sources) {
      const entries = result.get(source.provider_id) ?? [];
      entries.push(source);
      result.set(source.provider_id, entries);
    }
    return result;
  });

  const summaryCards = computed<ProviderSummaryCard[]>(() => {
    const total = store.providers.length;
    const enabled = store.providers.filter((item) => item.is_enabled).length;
    const disabled = total - enabled;
    const runtimeIssues = Object.values(providerRuntimeLevelMap.value).filter(
      (level) => level === "degraded",
    ).length;

    return [
      { key: "total", label: t("providerPage.summary.total"), value: total },
      { key: "enabled", label: t("providerPage.summary.enabled"), value: enabled },
      { key: "disabled", label: t("providerPage.summary.disabled"), value: disabled },
      { key: "runtime", label: t("providerPage.summary.runtimeIssues"), value: runtimeIssues },
    ];
  });

  const runtimeLevelLabel = (level: ProviderRuntimeLevel) =>
    t(`providerRuntimePage.status.${level}`);

  const runtimeBadgeClass = (level: ProviderRuntimeLevel) => {
    switch (level) {
      case "degraded":
        return "border-orange-200 bg-orange-50 text-orange-700 hover:bg-orange-50";
      case "healthy":
        return "border-emerald-200 bg-emerald-50 text-emerald-700 hover:bg-emerald-50";
      case "no_traffic":
        return "border-gray-200 bg-gray-100 text-gray-600 hover:bg-gray-100";
    }
  };

  const providerStateLabel = (provider: ProviderSummaryItem) =>
    provider.is_enabled ? t("providerPage.state.enabled") : t("providerPage.state.disabled");

  const providerStateClass = (provider: ProviderSummaryItem) =>
    provider.is_enabled
      ? "border-emerald-200 bg-emerald-50 text-emerald-700"
      : "border-gray-200 bg-gray-100 text-gray-500";

  const loadRuntimeLevels = async () => {
    try {
      const { items: runtimeItems } = await providerRuntimeService.getProviderRuntimeSnapshot({
        window: "1h",
        only_enabled: false,
      });
      providerRuntimeLevelMap.value = aggregateProviderRuntimeLevels(runtimeItems);
    } catch (err) {
      console.error("Failed to fetch provider runtime levels:", err);
      providerRuntimeLevelMap.value = {};
    }
  };

  const loadData = async () => {
    isLoading.value = true;
    error.value = null;
    try {
      await Promise.all([
        store.fetchProviders(),
        store.fetchProviderSources(),
        loadRuntimeLevels(),
      ]);
    } catch (err: unknown) {
      error.value = normalizeError(err, t("common.unknownError")).message;
    } finally {
      isLoading.value = false;
    }
  };

  const deleteProvider = async (provider: ProviderSummaryItem) => {
    await lifecycle.show({
      title: t("lifecycle.deleteProvider.title", { name: provider.name }),
      description: t("lifecycle.deleteProvider.description"),
      confirmLabel: t("lifecycle.deleteProvider.confirm"),
      preview: () => providerService.previewProviderDeletion(provider.id),
      apply: (preview) =>
        providerService.applyProviderDeletion(provider.id, {
          contract_version: preview.projection.contract_version,
          state_fingerprint: preview.state_fingerprint,
        }),
      onApplied: () => {
        providerBalanceStore.invalidateProvider(provider.id);
        toastController.success(t("providerPage.deleteSuccess"));
        void loadRuntimeLevels();
      },
    });
  };

  onMounted(() => {
    void loadData();
  });

  return {
    providers,
    sourcesByProviderId,
    isLoading,
    error,
    providerRuntimeLevelMap,
    summaryCards,
    runtimeLevelLabel,
    runtimeBadgeClass,
    providerStateLabel,
    providerStateClass,
    loadData,
    deleteProvider,
    lifecycle,
  };
}
