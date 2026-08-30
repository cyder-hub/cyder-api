import { useApiKeyStore } from "@/store/apiKeyStore";
import { useLogicalModelStore } from "@/store/logicalModelStore";
import { useModelStore } from "@/store/modelStore";
import { useProviderStore } from "@/store/providerStore";

export function useLifecycleStoreRefresh() {
  const apiKeyStore = useApiKeyStore();
  const logicalModelStore = useLogicalModelStore();
  const modelStore = useModelStore();
  const providerStore = useProviderStore();

  async function refreshLifecycleStores(): Promise<void> {
    await Promise.all([
      apiKeyStore.fetchApiKeys(),
      logicalModelStore.fetchList(),
      modelStore.fetchModels(),
      providerStore.fetchProviders(),
    ]);
  }

  return {
    apiKeyStore,
    logicalModelStore,
    modelStore,
    providerStore,
    refreshLifecycleStores,
  };
}
