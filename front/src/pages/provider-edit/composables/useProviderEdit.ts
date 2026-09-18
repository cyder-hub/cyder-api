import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute } from "vue-router";
import { useChannelDefinitionStore } from "@/store/channelDefinitionStore";

import * as providerService from "@/services/providers";
import { toastController } from "@/services/uiFeedback";
import type { ProviderListItem } from "@/services/types";
import type { EditingProviderData } from "../types";
import { createEmptyEditingProviderData } from "./providerEditState";
import { mapProviderCredentialSummary } from "./providerEditState";

export function useProviderEdit() {
  const { t } = useI18n();
  const route = useRoute();
  const channelDefinitions = useChannelDefinitionStore();

  const isLoading = ref(true);
  const errorMsg = ref<string | null>(null);
  const editingData = ref<EditingProviderData | null>(null);

  const providerId = computed(() => {
    const id = route.params.id;
    if (id) {
      const num = parseInt(id as string, 10);
      return isNaN(num) ? null : num;
    }
    return null;
  });

  const pageTitle = computed(() =>
    providerId.value || editingData.value?.id
      ? t("providerEditPage.titleEdit")
      : t("providerEditPage.titleAdd"),
  );

  const fetchProviderDetail = async (
    id: number,
  ): Promise<ProviderListItem | null> => {
    try {
      const response = await providerService.getProviderDetail(id);
      return response || null;
    } catch (error) {
      console.error(
        t("providerEditPage.alert.fetchDetailFailed", { providerId: id }),
        error,
      );
      toastController.error(
        t("providerEditPage.alert.fetchDetailFailed", { providerId: id }),
      );
      return null;
    }
  };

  const loadProvider = async () => {
    isLoading.value = true;
    errorMsg.value = null;

    let definitions;
    try {
      definitions = await channelDefinitions.fetchDefinitions();
    } catch {
      errorMsg.value = t("providerEditPage.alert.channelDefinitionsFailed");
      isLoading.value = false;
      return;
    }
    const initialDefinition = definitions[0];
    if (!initialDefinition) {
      errorMsg.value = t("providerEditPage.alert.channelDefinitionsEmpty");
      isLoading.value = false;
      return;
    }

    if (providerId.value) {
      const detail = await fetchProviderDetail(providerId.value);
      if (detail) {
        editingData.value = {
          id: detail.provider.id,
          revision: detail.provider.revision,
          name: detail.provider.name,
          provider_key: detail.provider.provider_key,
          is_enabled: detail.provider.is_enabled,
          credential_selection_mode: detail.provider.credential_selection_mode,
          channel_type: detail.provider.channel_type,
          config_structure_version: detail.provider.config_structure_version,
          channel_config: detail.provider.channel_config,
          balance_query_config: detail.provider.balance_query_config
            ? { ...detail.provider.balance_query_config }
            : null,
          models: detail.models.map((m) => ({
            id: m.model.id,
            revision: m.model.revision,
            public_name: m.model.public_name,
            upstream_model_name: m.model.upstream_model_name,
            model_kind: m.model.model_kind,
            billing_mode: m.model.billing_mode,
            persisted_billing_mode: m.model.billing_mode,
            billing_readiness: m.billing_readiness,
            channel: m.channel,
            is_enabled: m.model.is_enabled,
            is_direct_access_enabled: m.model.direct_access_enabled,
            isEditing: false,
            checkStatus: "unchecked" as const,
          })),
          provider_credentials: detail.provider_credentials
            .map(mapProviderCredentialSummary)
            .filter((key): key is NonNullable<typeof key> => key !== null),
        };
      } else {
        errorMsg.value = t("providerEditPage.alert.loadDataFailed", {
          providerId: providerId.value,
        });
      }
    } else {
      editingData.value = createEmptyEditingProviderData(initialDefinition);
    }

    isLoading.value = false;
  };

  onMounted(() => {
    void loadProvider();
  });

  return {
    providerId,
    isLoading,
    errorMsg,
    editingData,
    pageTitle,
    loadProvider,
  };
}
