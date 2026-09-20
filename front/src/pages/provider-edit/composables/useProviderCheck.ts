import { computed, ref, type Ref } from "vue";
import { useI18n } from "vue-i18n";

import * as providerService from "@/services/providers";
import { toastController } from "@/services/uiFeedback";
import type {
  ChannelConfig,
  ChannelType,
  ProviderCheckPayload,
} from "@/services/types";
import { useChannelDefinitionStore } from "@/store/channelDefinitionStore";
import type { EditingProviderData } from "../types";
import { validateGenerationApiPolicy } from "./channelContract";
import {
  buildEnabledApiKeyOptions,
  buildEnabledModelOptions,
  formatCheckChannelEvidence,
  type CheckDialogKind,
  type CheckOption,
} from "./providerCheckViewModel";

export interface ProviderDraftChannel {
  channel_type: ChannelType;
  channel_config: ChannelConfig;
}

export function useProviderCheck(
  editingData: Ref<EditingProviderData | null>,
  draftChannel: Ref<ProviderDraftChannel | null>,
) {
  const { t } = useI18n();
  const definitionStore = useChannelDefinitionStore();
  const isCheckDialogOpen = ref(false);
  const checkDialogKind = ref<CheckDialogKind | null>(null);
  const checkDialogModelValue = ref<string | null>(null);
  const checkDialogApiKeyValue = ref<string | null>(null);
  const targetModelIndex = ref<number | null>(null);
  const targetApiKeyIndex = ref<number | null>(null);

  const effectiveChannelType = computed(
    () => draftChannel.value?.channel_type ?? editingData.value?.channel_type ?? null,
  );
  const expectedCredentialForm = computed(() => {
    const type = effectiveChannelType.value;
    return type ? definitionStore.byType.get(type)?.credential_form ?? null : null;
  });
  const checkDialogTargetLabel = computed(() => {
    const data = editingData.value;
    if (!data || !checkDialogKind.value) return "";
    if (checkDialogKind.value === "model" && targetModelIndex.value !== null) {
      return data.models[targetModelIndex.value]?.public_name || t("providerEditPage.placeholderModelId");
    }
    if (checkDialogKind.value === "apiKey" && targetApiKeyIndex.value !== null) {
      const key = data.provider_credentials[targetApiKeyIndex.value];
      return key?.description || t("providerEditPage.alert.apiKeyNameFallback", {
        lastKeyChars: key?.key_last4 || "",
      });
    }
    return "";
  });
  const checkDialogModelOptions = computed<CheckOption[]>(() =>
    buildEnabledModelOptions(
      editingData.value?.models ?? [],
      (model) => model.public_name || t("providerEditPage.placeholderModelId"),
    ),
  );
  const checkDialogApiKeyOptions = computed<CheckOption[]>(() => {
    const form = expectedCredentialForm.value;
    if (!form) return [];
    return buildEnabledApiKeyOptions(
      editingData.value?.provider_credentials ?? [],
      form,
      (key) =>
        key.description ||
        t("providerEditPage.alert.apiKeyNameFallback", {
          lastKeyChars: key.key_last4,
        }),
    );
  });

  function setTargetStatus(
    kind: CheckDialogKind,
    index: number | null,
    status: "unchecked" | "checking" | "success" | "error",
    message?: string,
  ): void {
    const data = editingData.value;
    if (!data || index === null) return;
    const target =
      kind === "model" ? data.models[index] : data.provider_credentials[index];
    if (!target) return;
    target.checkStatus = status;
    target.checkMessage = message;
  }

  function failTarget(kind: CheckDialogKind, index: number, message: string): void {
    setTargetStatus(kind, index, "error", message);
    toastController.warn(message);
  }

  function closeDialog(): void {
    isCheckDialogOpen.value = false;
    checkDialogKind.value = null;
    checkDialogModelValue.value = null;
    checkDialogApiKeyValue.value = null;
    targetModelIndex.value = null;
    targetApiKeyIndex.value = null;
  }

  async function performCheck(
    kind: CheckDialogKind,
    modelIndex: number,
    apiKeyIndex: number,
  ): Promise<void> {
    const data = editingData.value;
    if (!data?.id) {
      toastController.warn(t("providerEditPage.alert.providerNotSavedForCheck"));
      return;
    }
    const model = data.models[modelIndex];
    const credential = data.provider_credentials[apiKeyIndex];
    if (!model?.id || !credential) return;
    const config = draftChannel.value?.channel_config ?? data.channel_config;
    const definition = definitionStore.byType.get(config.channel_type);
    const issue = definition ? validateGenerationApiPolicy(config.config.generation_api_policy, definition) : null;
    if (issue) {
      toastController.warn(t(`providerEditPage.channel.validation.${issue.code}`));
      return;
    }
    const targetIndex = kind === "model" ? modelIndex : apiKeyIndex;
    setTargetStatus(kind, targetIndex, "checking");
    const payload: ProviderCheckPayload = {
      model_id: model.id,
      provider_credential_id: credential.id,
      ...(draftChannel.value ? { draft_channel: draftChannel.value } : {}),
    };
    try {
      const result = await providerService.checkProviderConnection(data.id, payload);
      const evidence = formatCheckChannelEvidence(result, {
        channel: t(`providerEditPage.channel.types.${result.channel_api.channel_type}`),
        api: t(`providerEditPage.channel.apis.${result.channel_api.api_id}`),
        credential: credential.description || credential.key_last4,
      });
      setTargetStatus(kind, targetIndex, "success", evidence);
      toastController.success(t("providerEditPage.alert.checkSuccess"), evidence);
    } catch (caught) {
      const message = caught instanceof Error ? caught.message : t("common.unknownError");
      setTargetStatus(kind, targetIndex, "error", message);
      toastController.error(t("providerEditPage.alert.checkFailed", { error: message }));
    }
  }

  function openCheckFlow(kind: CheckDialogKind, index: number): void {
    const data = editingData.value;
    if (!data?.id) {
      toastController.warn(t("providerEditPage.alert.providerNotSavedForCheck"));
      return;
    }
    if (kind === "model") {
      const model = data.models[index];
      if (!model?.id || !model.capabilities.includes("CONVERSATION") || !model.is_enabled) {
        failTarget(kind, index, t("providerEditPage.alert.checkChatOnly"));
        return;
      }
      targetModelIndex.value = index;
    } else {
      const credential = data.provider_credentials[index];
      if (
        !credential?.is_enabled ||
        credential.credential_form !== expectedCredentialForm.value
      ) {
        failTarget(kind, index, t("providerEditPage.alert.credentialIncompatible"));
        return;
      }
      targetApiKeyIndex.value = index;
    }
    checkDialogKind.value = kind;
    checkDialogModelValue.value = null;
    checkDialogApiKeyValue.value = null;

    const models = checkDialogModelOptions.value;
    const credentials = checkDialogApiKeyOptions.value;
    if (models.length === 0) {
      failTarget(kind, index, t("providerEditPage.alert.noModelForCheck"));
      closeDialog();
      return;
    }
    if (credentials.length === 0) {
      failTarget(kind, index, t("providerEditPage.alert.noApiKeyForCheck"));
      closeDialog();
      return;
    }
    if (kind !== "model" && models.length === 1) {
      checkDialogModelValue.value = String(models[0].value);
    }
    if (kind !== "apiKey" && credentials.length === 1) {
      checkDialogApiKeyValue.value = String(credentials[0].value);
    }

    const modelIndex =
      kind === "model"
        ? targetModelIndex.value
        : checkDialogModelValue.value === null
          ? null
          : Number(checkDialogModelValue.value);
    const apiKeyIndex =
      kind === "apiKey"
        ? targetApiKeyIndex.value
        : checkDialogApiKeyValue.value === null
          ? null
          : Number(checkDialogApiKeyValue.value);
    if (modelIndex !== null && apiKeyIndex !== null) {
      void performCheck(kind, modelIndex, apiKeyIndex);
      closeDialog();
      return;
    }
    isCheckDialogOpen.value = true;
  }

  function handleConfirmCheck(): void {
    const kind = checkDialogKind.value;
    if (!kind) return;
    const modelIndex =
      kind === "model"
        ? targetModelIndex.value
        : checkDialogModelValue.value === null
          ? null
          : Number(checkDialogModelValue.value);
    const apiKeyIndex =
      kind === "apiKey"
        ? targetApiKeyIndex.value
        : checkDialogApiKeyValue.value === null
          ? null
          : Number(checkDialogApiKeyValue.value);
    if (modelIndex === null || apiKeyIndex === null) return;
    closeDialog();
    void performCheck(kind, modelIndex, apiKeyIndex);
  }

  return {
    isCheckDialogOpen,
    checkDialogKind,
    checkDialogTargetLabel,
    checkDialogModelOptions,
    checkDialogApiKeyOptions,
    checkDialogModelValue,
    checkDialogApiKeyValue,
    handleCheck: openCheckFlow,
    handleConfirmCheck,
    closeCheckDialog: closeDialog,
  };
}
