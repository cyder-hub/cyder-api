<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { RouteName } from "@/router/route-names";
import { Loader2 } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import SectionHeader from "@/components/SectionHeader.vue";
import { useAuthStore } from "@/store/authStore";
import { useChannelDefinitionStore } from "@/store/channelDefinitionStore";
import { useProviderStore } from "@/store/providerStore";
import * as providerService from "@/services/providers";
import { toastController } from "@/services/uiFeedback";
import type {
  ChannelDefinition,
  ChannelSwitchPreview,
  ChannelType,
  ProviderBalanceQueryOptions,
} from "@/services/types";
import type { EditingProviderData } from "../types";
import type { ProviderDraftChannel } from "../composables/useProviderCheck";
import ProviderBalanceQueryForm from "./ProviderBalanceQueryForm.vue";
import ProviderChannelConfigFields from "./ProviderChannelConfigFields.vue";
import {
  buildChannelConfig,
  cloneGenerationApiPolicy,
  createChannelConfigDraft,
  validateChannelConfigDraft,
  validateGenerationApiPolicy,
  type ChannelConfigDraft,
  type ChannelConfigValidationIssue,
} from "../composables/channelContract";
import {
  activateProviderChannelDraft,
  beginProviderChannelPreview,
  buildProviderBalanceQueryMutation,
  buildProviderBootstrapPayload,
  buildProviderBootstrapPreview,
  buildProviderUpdatePayload,
  clearProviderChannelDraftSession,
  commitProviderChannelPreview,
  createProviderBalanceQueryFormState,
  createProviderBootstrapFormState,
  createProviderChannelDraftSession,
  hydrateEditingProviderDataFromBootstrap,
  invalidateProviderChannelPreview,
  isProviderRevisionConflict,
  providerChannelPreviewIsCurrent,
  providerChannelPreviewTokenIsCurrent,
  providerUpdateErrorMessage,
  providerCommittedReceipt,
  rebaseEditingProviderDataFromProvider,
  rebaseProviderBalanceQueryFormState,
  resetProviderBalanceQueryFormState,
  syncProviderBootstrapFormState,
  validateProviderBalanceQueryFormState,
  type ProviderBalanceQueryValidationIssue,
} from "../composables/providerEditState";

const providerApiKeyModes = ["QUEUE", "RANDOM"] as const;
const { t } = useI18n();
const router = useRouter();
const authStore = useAuthStore();
const providerStore = useProviderStore();
const definitionStore = useChannelDefinitionStore();
const editingData = defineModel<EditingProviderData>("editingData", { required: true });
const emit = defineEmits<{
  draftChannelChange: [draft: ProviderDraftChannel | null];
}>();

function requireDefinition(channelType: ChannelType): ChannelDefinition {
  const definition = definitionStore.byType.get(channelType);
  if (!definition) throw new Error("Channel definition is unavailable");
  return definition;
}

const quickStart = reactive(
  createProviderBootstrapFormState(
    requireDefinition(editingData.value.channel_type),
    editingData.value,
  ),
);
const credentialSecret = ref("");
const channelValidationIssue = ref<ChannelConfigValidationIssue | null>(null);
const channelDraftSession = reactive(createProviderChannelDraftSession());
const channelSwitchPreview = ref<ChannelSwitchPreview | null>(null);
const channelSwitchPreviewError = ref<string | null>(null);
const channelConflictNotice = ref<string | null>(null);
const channelSwitchPreviewLoading = ref(false);
const balanceQueryState = reactive(
  createProviderBalanceQueryFormState(editingData.value.balance_query_config),
);
const balanceQueryOptions = ref<ProviderBalanceQueryOptions | null>(null);
const balanceQueryOptionsLoading = ref(false);
const balanceQueryOptionsError = ref(false);
const balanceQueryValidationIssue = ref<ProviderBalanceQueryValidationIssue | null>(null);
const balanceQueryBackendError = ref<string | null>(null);
const isSubmitting = ref(false);
const pendingAction = ref<"save" | "test" | null>(null);
let balanceOptionsRequestEpoch = 0;

const definitions = computed(() => definitionStore.definitions);
const selectedDefinition = computed(() => requireDefinition(quickStart.channel_type));
const isChannelTypeChange = computed(
  () => !!editingData.value.id && editingData.value.channel_type !== quickStart.channel_type,
);
const channelConfigFingerprint = computed(() =>
  JSON.stringify(buildChannelConfig(quickStart, selectedDefinition.value)),
);
const channelSwitchPreviewCurrent = computed(
  () =>
    channelSwitchPreview.value !== null &&
    providerChannelPreviewIsCurrent(
      channelDraftSession,
      channelConfigFingerprint.value,
    ),
);
const preview = computed(() =>
  buildProviderBootstrapPreview(quickStart, editingData.value.id ? null : undefined),
);
const incompatibleModelImpacts = computed(
  () => channelSwitchPreview.value?.models.filter((model) =>
    model.operations.some((operation) => !operation.executable) && (
      model.operations.some((operation) => !operation.channel_compatible) || !model.model_enabled || !editingData.value.is_enabled ||
      !channelSwitchPreview.value?.generation_policy_switch.issues.length ||
      !!validateGenerationApiPolicy(quickStart.generation_api_policy, selectedDefinition.value)
    ),
  ) ?? [],
);
const changedPatchImpacts = computed(
  () =>
    channelSwitchPreview.value?.patches.filter(
      (patch) =>
        patch.current_applicability !== patch.applicability ||
        patch.current_api_enabled !== patch.api_enabled,
    ) ?? [],
);
const expectedCredentialLabel = computed(() =>
  t(`providerEditPage.channel.credentials.${selectedDefinition.value.credential_form}`),
);

function invalidateChannelPreview(): void {
  channelValidationIssue.value = null;
  channelSwitchPreview.value = null;
  channelSwitchPreviewError.value = null;
  invalidateProviderChannelPreview(channelDraftSession);
}

function savedBaselineDraft(
  definition: ChannelDefinition,
): ChannelConfigDraft | undefined {
  const data = editingData.value;
  if (!data.id || data.channel_type !== definition.channel_type) return undefined;
  return createChannelConfigDraft(definition, data.channel_config);
}

function handleChannelChange(channelType: ChannelType): void {
  const nextDefinition = requireDefinition(channelType);
  const restored = activateProviderChannelDraft(
    channelDraftSession,
    nextDefinition,
    quickStart,
    selectedDefinition.value,
    savedBaselineDraft(nextDefinition),
  );
  Object.assign(quickStart, restored);
  channelConflictNotice.value = null;
  invalidateChannelPreview();
}

watch(
  () => [quickStart.base_url, quickStart.project, quickStart.location, quickStart.use_proxy],
  invalidateChannelPreview,
);

watch(
  channelConfigFingerprint,
  () => {
    emit(
      "draftChannelChange",
      {
            channel_type: selectedDefinition.value.channel_type,
            channel_config: buildChannelConfig(quickStart, selectedDefinition.value),
          },
    );
  },
  { immediate: true },
);

watch(
  () => editingData.value.id,
  (providerId, previousId) => {
    if (previousId !== undefined && previousId !== providerId) {
      clearProviderChannelDraftSession(channelDraftSession);
      channelConflictNotice.value = null;
    }
    syncProviderBootstrapFormState(
      quickStart,
      requireDefinition(editingData.value.channel_type),
      editingData.value,
    );
    invalidateChannelPreview();
  },
);

async function previewChannelSwitch(): Promise<void> {
  const data = editingData.value;
  if (!data.id || channelSwitchPreviewLoading.value) return;
  const issue = validateChannelConfigDraft(quickStart, selectedDefinition.value, false);
  channelValidationIssue.value = issue;
  if (issue) {
    toastController.warn(t(`providerEditPage.channel.validation.${issue.code}`));
    return;
  }
  const requestDraftFingerprint = channelConfigFingerprint.value;
  const requestRevision = data.revision;
  const requestToken = beginProviderChannelPreview(channelDraftSession);
  channelSwitchPreviewLoading.value = true;
  channelSwitchPreviewError.value = null;
  try {
    const result = await providerService.previewProviderChannelSwitch(
      data.id,
      buildChannelConfig(quickStart, selectedDefinition.value),
    );
    if (
      requestDraftFingerprint !== channelConfigFingerprint.value ||
      requestRevision !== editingData.value.revision ||
      !providerChannelPreviewTokenIsCurrent(channelDraftSession, requestToken)
    ) {
      return;
    }
    quickStart.generation_api_policy = cloneGenerationApiPolicy(result.generation_policy_switch.policy);
    channelSwitchPreview.value = result;
    channelConflictNotice.value = null;
    commitProviderChannelPreview(
      channelDraftSession,
      requestToken,
      channelConfigFingerprint.value,
    );
  } catch (caught) {
    if (providerChannelPreviewTokenIsCurrent(channelDraftSession, requestToken)) {
      channelSwitchPreview.value = null;
      channelSwitchPreviewError.value = providerUpdateErrorMessage(
        caught,
        t("common.unknownError"),
      );
    }
  } finally {
    channelSwitchPreviewLoading.value = false;
  }
}

function resetChannelDraft(): void {
  clearProviderChannelDraftSession(channelDraftSession);
  channelConflictNotice.value = null;
  syncProviderBootstrapFormState(quickStart, requireDefinition(editingData.value.channel_type), editingData.value);
  invalidateChannelPreview();
}

watch(
  () => [
    balanceQueryState.enabled,
    balanceQueryState.url,
    balanceQueryState.auth_type,
    balanceQueryState.currency,
    balanceQueryState.use_proxy,
    balanceQueryState.expression,
  ],
  () => {
    balanceQueryValidationIssue.value = null;
    balanceQueryBackendError.value = null;
  },
);

async function loadBalanceQueryOptions(): Promise<void> {
  if (!editingData.value.id || balanceQueryOptionsLoading.value) return;
  const requestEpoch = ++balanceOptionsRequestEpoch;
  balanceQueryOptionsLoading.value = true;
  balanceQueryOptionsError.value = false;
  try {
    const options = await providerService.getProviderBalanceQueryOptions();
    if (requestEpoch === balanceOptionsRequestEpoch) balanceQueryOptions.value = options;
  } catch {
    if (requestEpoch === balanceOptionsRequestEpoch) {
      balanceQueryOptions.value = null;
      balanceQueryOptionsError.value = true;
    }
  } finally {
    if (requestEpoch === balanceOptionsRequestEpoch) balanceQueryOptionsLoading.value = false;
  }
}

watch(
  () => editingData.value.id,
  (providerId) => {
    resetProviderBalanceQueryFormState(balanceQueryState, editingData.value.balance_query_config);
    balanceQueryValidationIssue.value = null;
    balanceQueryBackendError.value = null;
    credentialSecret.value = "";
    if (providerId) void loadBalanceQueryOptions();
  },
  { immediate: true },
);

function resetBalanceQueryDraft(): void {
  resetProviderBalanceQueryFormState(balanceQueryState);
  balanceQueryValidationIssue.value = null;
  balanceQueryBackendError.value = null;
}

function validateCoreForm(forBootstrap: boolean): boolean {
  if (!quickStart.provider_name.trim()) {
    toastController.warn(t("providerEditPage.alert.nameRequired"));
    return false;
  }
  if (forBootstrap && !quickStart.provider_key.trim()) {
    toastController.warn(t("providerEditPage.alert.providerKeyRequired"));
    return false;
  }
  const issue = validateChannelConfigDraft(quickStart, selectedDefinition.value);
  channelValidationIssue.value = issue;
  if (issue) {
    toastController.warn(t(`providerEditPage.channel.validation.${issue.code}`));
    return false;
  }
  return true;
}

async function handleBootstrap(): Promise<void> {
  if (isSubmitting.value || !validateCoreForm(true)) return;
  if (!credentialSecret.value) {
    toastController.warn(t("providerEditPage.alert.credentialRequired"));
    return;
  }
  const payload = buildProviderBootstrapPayload(
    quickStart,
    selectedDefinition.value,
    credentialSecret.value,
    false,
  );
  isSubmitting.value = true;
  pendingAction.value = "save";
  try {
    const response = await providerService.bootstrapProvider(payload);
    hydrateEditingProviderDataFromBootstrap(editingData.value, response);
    clearProviderChannelDraftSession(channelDraftSession);
    channelConflictNotice.value = null;
    syncProviderBootstrapFormState(
      quickStart,
      requireDefinition(editingData.value.channel_type),
      editingData.value,
    );
    invalidateChannelPreview();
    void providerStore.fetchProviders().catch(() => undefined);
    toastController.success(t("providerEditPage.alert.bootstrapSaveSuccess"));
    void router.replace({ name: RouteName.ProviderEdit, params: { id: response.provider.id } });
  } catch (caught) {
    const committed = providerCommittedReceipt(caught);
    if (committed?.resource_kind === "provider") {
      // Keep the saved identity even if the following read fails. This page
      // must not remain a create form for an already committed Provider.
      editingData.value.id = committed.resource_id;
      void providerStore.fetchProviders().catch(() => undefined);
      toastController.warn(t("providerEditPage.alert.committedSyncFailed"));
      void router.replace({ name: RouteName.ProviderEdit, params: { id: committed.resource_id } });
      return;
    }
    toastController.error(
      t("providerEditPage.alert.bootstrapFailed", {
        error: providerUpdateErrorMessage(caught, t("common.unknownError")),
      }),
    );
  } finally {
    payload.credential = "";
    credentialSecret.value = "";
    isSubmitting.value = false;
    pendingAction.value = null;
  }
}

async function refreshProviderAfterRevisionConflict(data: EditingProviderData): Promise<boolean> {
  if (!data.id) return false;
  try {
    const latest = await providerService.getProviderDetail(data.id);
    rebaseEditingProviderDataFromProvider(data, latest.provider);
    rebaseProviderBalanceQueryFormState(balanceQueryState, data.balance_query_config);
    invalidateChannelPreview();
    void providerStore.fetchProviders().catch(() => undefined);
    return true;
  } catch {
    return false;
  }
}

async function handleUpdateProvider(): Promise<void> {
  const data = editingData.value;
  if (!data.id || isSubmitting.value || !validateCoreForm(false)) return;
  if (isChannelTypeChange.value && !channelSwitchPreviewCurrent.value) {
    toastController.warn(t("providerEditPage.channel.previewRequired"));
    return;
  }

  const balanceQueryMutation = buildProviderBalanceQueryMutation(balanceQueryState);
  if (balanceQueryMutation !== undefined) {
    const issue = validateProviderBalanceQueryFormState(
      balanceQueryState,
      balanceQueryOptions.value,
    );
    if (issue) {
      balanceQueryValidationIssue.value = issue;
      toastController.warn(t(`providerEditPage.balanceQuery.validation.${issue.code}`));
      return;
    }
  }

  isSubmitting.value = true;
  pendingAction.value = "save";
  try {
    const updated = await providerService.updateProvider(
      data.id,
      buildProviderUpdatePayload(
        data,
        quickStart,
        selectedDefinition.value,
        balanceQueryMutation,
      ),
    );
    rebaseEditingProviderDataFromProvider(data, updated);
    clearProviderChannelDraftSession(channelDraftSession);
    channelConflictNotice.value = null;
    syncProviderBootstrapFormState(
      quickStart,
      requireDefinition(data.channel_type),
      data,
    );
    resetProviderBalanceQueryFormState(balanceQueryState, data.balance_query_config);
    invalidateChannelPreview();
    void providerStore.fetchProviders().catch(() => undefined);
    providerStore.notifyBalanceConfigurationChanged(data.id);
    toastController.success(t("providerEditPage.alert.baseInfoUpdateSuccess"));
  } catch (caught) {
    const committed = providerCommittedReceipt(caught);
    if (committed?.resource_kind === "provider" && committed.resource_id === data.id) {
      const refreshed = await refreshProviderAfterRevisionConflict(data);
      if (refreshed) {
        clearProviderChannelDraftSession(channelDraftSession);
        syncProviderBootstrapFormState(quickStart, requireDefinition(data.channel_type), data);
        resetProviderBalanceQueryFormState(balanceQueryState, data.balance_query_config);
      }
      providerStore.notifyBalanceConfigurationChanged(data.id);
      channelConflictNotice.value = t(refreshed
        ? "providerEditPage.alert.committedSyncFailed"
        : "providerEditPage.alert.committedReadFailed");
      toastController.warn(channelConflictNotice.value);
      return;
    }
    const operatorError = providerUpdateErrorMessage(caught, t("common.unknownError"));
    if (isProviderRevisionConflict(caught)) {
      const refreshed = await refreshProviderAfterRevisionConflict(data);
      channelConflictNotice.value = t(
        refreshed
          ? "providerEditPage.channel.revisionConflict"
          : "providerEditPage.channel.conflictRefreshFailed",
      );
      balanceQueryBackendError.value = t(
        refreshed
          ? "providerEditPage.balanceQuery.revisionConflict"
          : "providerEditPage.balanceQuery.conflictRefreshFailed",
      );
    } else if (balanceQueryMutation !== undefined) {
      balanceQueryBackendError.value = t("providerEditPage.balanceQuery.saveFailed", {
        error: operatorError,
      });
    }
    toastController.error(
      t("providerEditPage.alert.baseInfoSaveFailed", {
        error: channelConflictNotice.value || balanceQueryBackendError.value || operatorError,
      }),
    );
  } finally {
    isSubmitting.value = false;
    pendingAction.value = null;
  }
}

watch(
  () => authStore.lifecycle,
  (lifecycle) => {
    if (lifecycle === "anonymous") credentialSecret.value = "";
  },
);
onBeforeUnmount(() => {
  balanceOptionsRequestEpoch += 1;
  clearProviderChannelDraftSession(channelDraftSession);
  credentialSecret.value = "";
});
</script>

<template>
  <section class="space-y-5 rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
    <SectionHeader
      :title="editingData.id ? t('providerEditPage.sections.provider.title') : t('providerEditPage.sections.quickStart.title')"
      :help="editingData.id ? t('providerEditPage.sections.provider.description') : t('providerEditPage.sections.quickStart.description')"
      :help-label="t('providerEditPage.sections.provider.title')"
    />

    <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
      <div class="space-y-1.5">
        <Label for="provider-name" class="text-gray-700">
          {{ t("providerEditPage.labelName") }}<span class="ml-0.5 text-red-500">*</span>
        </Label>
        <Input id="provider-name" v-model="quickStart.provider_name" />
      </div>
      <div class="space-y-1.5">
        <Label for="provider-key" class="text-gray-700">
          {{ t("providerEditPage.labelProviderKey") }}<span v-if="!editingData.id" class="ml-0.5 text-red-500">*</span>
        </Label>
        <Input
          id="provider-key"
          v-model="quickStart.provider_key"
          class="font-mono text-sm"
          :disabled="!!editingData.id"
          autocomplete="off"
        />
      </div>
      <div v-if="editingData.id" class="flex items-center justify-between rounded-lg border border-gray-200 p-3.5">
        <Label for="provider-enabled" class="cursor-pointer text-gray-700">{{ t("providerEditPage.labelEnabled") }}</Label>
        <Switch id="provider-enabled" v-model="editingData.is_enabled" />
      </div>
      <div v-if="editingData.id" class="space-y-1.5">
        <Label class="text-gray-700">{{ t("providerEditPage.labelApiKeyMode") }}</Label>
        <Select v-model="editingData.credential_selection_mode">
          <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem v-for="mode in providerApiKeyModes" :key="mode" :value="mode">
              {{ t(`providerEditPage.apiKeyModes.${mode}`) }}
            </SelectItem>
          </SelectContent>
        </Select>
      </div>
    </div>

    <div class="space-y-4 border-t border-gray-100 pt-5">
      <h3 class="text-sm font-semibold text-gray-900">{{ t("providerEditPage.channel.title") }}</h3>
      <ProviderChannelConfigFields
        v-model="quickStart"
        :definitions="definitions"
        :validation-issue="channelValidationIssue"
        @channel-change="handleChannelChange"
      />
      <p v-if="channelConflictNotice" role="alert" class="text-sm text-amber-700">
        {{ channelConflictNotice }}
      </p>
    </div>

    <div v-if="isChannelTypeChange" class="space-y-3 border-t border-gray-100 pt-5">
      <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <h3 class="text-sm font-semibold text-gray-900">{{ t("providerEditPage.channel.switchTitle") }}</h3>
          <p class="mt-1 text-xs leading-5 text-gray-500">{{ t("providerEditPage.channel.switchPreserves") }}</p>
        </div>
        <Button variant="outline" size="sm" :disabled="channelSwitchPreviewLoading" @click="previewChannelSwitch">
          <Loader2 v-if="channelSwitchPreviewLoading" class="mr-1.5 h-4 w-4 animate-spin" />
          {{ t("providerEditPage.channel.previewSwitch") }}
        </Button>
      </div>
      <p v-if="channelSwitchPreviewError" class="text-sm text-red-600">
        {{ t("providerEditPage.channel.previewFailed", { error: channelSwitchPreviewError }) }}
      </p>
      <div v-if="channelSwitchPreviewCurrent && channelSwitchPreview" class="space-y-3 border-t border-gray-100 pt-3">
        <p v-if="channelSwitchPreview.generation_policy_switch.issues.length && validateChannelConfigDraft(quickStart, selectedDefinition)" role="status" class="text-sm text-gray-700">
          {{ t("providerEditPage.channel.policyConflict") }}
        </p>
        <p v-if="channelSwitchPreview.generation_policy_switch.default_reset" class="text-xs text-gray-600">{{ t("providerEditPage.channel.defaultReset") }}</p>
        <p v-if="channelSwitchPreview.generation_policy_switch.cleared_apis.length" class="text-xs text-gray-600">
          {{ t("providerEditPage.channel.clearedApis", { apis: channelSwitchPreview.generation_policy_switch.cleared_apis.map((id) => t(`providerEditPage.channel.apis.${id}`)).join(", ") }) }}
        </p>
        <div class="flex flex-wrap gap-2">
          <Badge variant="secondary">{{ t("providerEditPage.channel.modelsPreserved", { count: channelSwitchPreview.models.length }) }}</Badge>
          <Badge variant="secondary">{{ t("providerEditPage.channel.credentialsPreserved", { count: editingData.provider_credentials.length }) }}</Badge>
          <Badge v-if="channelSwitchPreview.incompatible_credential_ids.length" variant="outline" class="text-amber-700">
            {{ t("providerEditPage.channel.credentialsIncompatible", { count: channelSwitchPreview.incompatible_credential_ids.length }) }}
          </Badge>
        </div>
        <p v-if="channelSwitchPreview.cleared_fields.length" class="text-xs text-gray-600">
          {{ t("providerEditPage.channel.clearedFields", { fields: channelSwitchPreview.cleared_fields.map((field) => t(`providerEditPage.channel.fields.${field}`)).join(", ") }) }}
        </p>
        <ul v-if="incompatibleModelImpacts.length" class="divide-y divide-gray-100 text-sm">
          <li v-for="impact in incompatibleModelImpacts" :key="impact.model_id" class="py-2">
            <span class="font-mono text-xs text-gray-700">#{{ impact.model_id }}</span>
            <span class="ml-2 text-gray-600">{{ impact.operations.find((operation) => !operation.executable)?.failure_reason || t("providerEditPage.channel.notExecutable") }}</span>
          </li>
        </ul>
        <div v-if="changedPatchImpacts.length" class="space-y-2 border-t border-gray-100 pt-3">
          <p class="text-xs font-medium text-gray-700">
            {{ t("providerEditPage.channel.patchImpacts", { count: changedPatchImpacts.length }) }}
          </p>
          <ul class="divide-y divide-gray-100 rounded-lg border border-gray-200 px-3 text-sm">
            <li
              v-for="patch in changedPatchImpacts"
              :key="patch.variant_id"
              class="flex min-h-11 flex-col justify-center gap-1 py-2 sm:flex-row sm:items-center sm:justify-between"
            >
              <span class="font-mono text-xs text-gray-700">
                #{{ patch.variant_id }} · {{ t(`requestPatchVariant.contracts.${patch.request_contract}`) }}
              </span>
              <span class="text-xs text-gray-600">
                {{ patch.current_applicability }} → {{ patch.applicability }}
                <span v-if="!patch.api_enabled"> · {{ t("providerEditPage.channel.patchApiDisabled") }}</span>
              </span>
            </li>
          </ul>
          <p class="text-xs leading-5 text-gray-500">
            {{ t("providerEditPage.channel.patchPreserved") }}
          </p>
        </div>
      </div>
    </div>

    <template v-if="!editingData.id">
      <div class="grid grid-cols-1 gap-4 border-t border-gray-100 pt-5 sm:grid-cols-2">
        <div class="space-y-1.5 sm:col-span-2">
          <Label for="bootstrap-credential" class="text-gray-700">
            {{ expectedCredentialLabel }}<span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Input
            id="bootstrap-credential"
            v-model="credentialSecret"
            type="password"
            class="font-mono text-sm"
            autocomplete="new-password"
          />
          <p class="text-xs leading-5 text-gray-500">{{ t("providerEditPage.channel.secretLocalOnly") }}</p>
        </div>
        <div class="space-y-1.5 sm:col-span-2">
          <Label for="bootstrap-credential-description" class="text-gray-700">{{ t("providerEditPage.quickStart.labelApiKeyDescription") }}</Label>
          <Input id="bootstrap-credential-description" v-model="quickStart.api_key_description" />
        </div>
      </div>
    </template>

    <ProviderBalanceQueryForm
      v-if="editingData.id"
      v-model="balanceQueryState"
      :options="balanceQueryOptions"
      :options-loading="balanceQueryOptionsLoading"
      :options-error="balanceQueryOptionsError"
      :validation-issue="balanceQueryValidationIssue"
      :backend-error="balanceQueryBackendError"
      @retry-options="loadBalanceQueryOptions"
      @reset="resetBalanceQueryDraft"
    />

    <dl class="grid grid-cols-1 gap-3 border-t border-gray-100 pt-4 sm:grid-cols-2">
      <div><dt class="text-xs text-gray-500">{{ t("providerEditPage.preview.providerName") }}</dt><dd class="mt-1 break-all font-mono text-sm">{{ preview.provider_name }}</dd></div>
      <div><dt class="text-xs text-gray-500">{{ t("providerEditPage.preview.providerKey") }}</dt><dd class="mt-1 break-all font-mono text-sm">{{ preview.provider_key }}</dd></div>
    </dl>

    <div class="flex flex-col gap-2 border-t border-gray-100 pt-4 sm:flex-row sm:justify-end">
      <Button v-if="editingData.id" variant="ghost" class="w-full sm:w-auto" :disabled="isSubmitting" @click="resetChannelDraft">{{ t("common.cancel") }}</Button>
      <Button
        v-if="editingData.id"
        class="w-full sm:w-auto"
        :disabled="isSubmitting"
        @click="handleUpdateProvider"
      >
        <Loader2 v-if="pendingAction === 'save'" class="mr-1.5 h-4 w-4 animate-spin" />
        {{ t(pendingAction === "save" ? "common.saving" : "providerEditPage.buttonUpdateBaseInfo") }}
      </Button>
      <template v-else>
        <Button class="w-full sm:w-auto" :disabled="isSubmitting" @click="handleBootstrap">
          <Loader2 v-if="pendingAction === 'save'" class="mr-1.5 h-4 w-4 animate-spin" />
          {{ t(pendingAction === "save" ? "common.saving" : "providerEditPage.buttonSaveOnly") }}
        </Button>
      </template>
    </div>
  </section>
</template>
