import { useLogicalModelStore } from "@/store/logicalModelStore";
import { useModelStore } from "@/store/modelStore";
import { useProviderStore } from "@/store/providerStore";

export function useCatalogStoreRefresh() {
  const logicalModelStore = useLogicalModelStore();
  const modelStore = useModelStore();
  const providerStore = useProviderStore();

  async function refreshCatalogStores(): Promise<void> {
    await Promise.all([
      logicalModelStore.fetchList(),
      modelStore.fetchModels(),
      providerStore.fetchProviders(),
    ]);
  }

  return {
    logicalModelStore,
    modelStore,
    providerStore,
    refreshCatalogStores,
  };
}
