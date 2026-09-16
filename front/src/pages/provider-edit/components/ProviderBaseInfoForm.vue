<template>
  <section class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
    <SectionHeader
      :title="
        editingData.id
          ? $t('providerEditPage.sections.logicalProvider.title')
          : $t('providerEditPage.sections.quickStart.title')
      "
      :help="
        editingData.id
          ? $t('providerEditPage.sections.logicalProvider.description')
          : $t('providerEditPage.sections.quickStart.description')
      "
      :help-label="
        editingData.id
          ? $t('providerEditPage.sections.logicalProvider.title')
          : $t('providerEditPage.sections.quickStart.title')
      "
    />

    <div class="space-y-4 rounded-lg border border-gray-200 bg-gray-50/40 p-3.5 sm:p-4">
      <div>
        <h3 class="text-sm font-semibold text-gray-900">
          {{ $t("providerEditPage.sections.logicalProvider.title") }}
        </h3>
        <p class="mt-1 text-xs leading-5 text-gray-500">
          {{ $t("providerEditPage.sections.logicalProvider.description") }}
        </p>
      </div>

      <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <div class="space-y-1.5">
          <Label for="provider_name" class="text-gray-700">{{ $t("providerEditPage.labelName") }}</Label>
          <Input
            id="provider_name"
            v-model="quickStart.provider_name"
            class="font-mono text-sm"
            :placeholder="$t('providerEditPage.quickStart.placeholderProviderName')"
          />
        </div>

        <div class="space-y-1.5">
          <Label for="provider_key" class="text-gray-700">
            {{ $t("providerEditPage.labelProviderKey") }}
            <span v-if="!editingData.id" class="ml-0.5 text-red-500">*</span>
          </Label>
          <Input
            id="provider_key"
            v-model="quickStart.provider_key"
            class="font-mono text-sm"
            :disabled="!!editingData.id"
            :placeholder="$t('providerEditPage.quickStart.placeholderProviderKey')"
          />
        </div>

        <div
          v-if="editingData.id"
          class="flex items-center justify-between rounded-lg border border-gray-200 bg-white p-3.5"
        >
          <Label for="provider_enabled" class="cursor-pointer text-gray-700">
            {{ $t("providerEditPage.labelEnabled") }}
          </Label>
          <Switch id="provider_enabled" v-model="editingData.is_enabled" />
        </div>

        <div v-if="editingData.id" class="space-y-1.5">
          <Label for="credential_selection_mode" class="text-gray-700">{{ $t("providerEditPage.labelApiKeyMode") }}</Label>
          <Select v-model="editingData.credential_selection_mode">
            <SelectTrigger id="credential_selection_mode" class="w-full">
              <SelectValue :placeholder="$t('providerEditPage.placeholderApiKeyMode')" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem v-for="mode in providerApiKeyModes" :key="mode" :value="mode">
                {{ $t(`providerEditPage.apiKeyModes.${mode}`) }}
              </SelectItem>
            </SelectContent>
          </Select>
        </div>

        <div v-if="!editingData.id" class="space-y-1.5">
          <Label for="provider_bootstrap_api_key" class="text-gray-700">
            {{ $t("providerEditPage.quickStart.labelApiKey") }}
            <span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Input
            id="provider_bootstrap_api_key"
            v-model="quickStart.api_key"
            type="password"
            class="font-mono text-sm"
            :placeholder="$t('providerEditPage.placeholderApiKey')"
          />
        </div>

        <div v-if="!editingData.id" class="space-y-1.5">
          <Label for="provider_bootstrap_model_name" class="text-gray-700">
            {{ $t("providerEditPage.quickStart.labelModelName") }}
            <span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Input id="provider_bootstrap_public_name" v-model="quickStart.public_name" class="font-mono text-sm" />
        </div>

        <div v-if="!editingData.id" class="space-y-1.5">
          <Label for="provider_bootstrap_model_kind" class="text-gray-700">
            {{ $t("modelEditPage.labelModelKind") }}
            <span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Select v-model="quickStart.model_kind">
            <SelectTrigger id="provider_bootstrap_model_kind" class="w-full"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem v-for="kind in ['CHAT', 'EMBEDDING', 'RERANK']" :key="kind" :value="kind">
                {{ $t(`modelKinds.${kind}`) }}
              </SelectItem>
            </SelectContent>
          </Select>
        </div>

        <div v-if="!editingData.id" class="space-y-1.5 sm:col-span-2">
          <Label for="provider-bootstrap-billing-mode" class="text-gray-700">
            {{ $t("modelBilling.label") }}
            <span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Select v-model="quickStart.billing_mode">
            <SelectTrigger id="provider-bootstrap-billing-mode" class="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem v-for="mode in MODEL_BILLING_MODES" :key="mode" :value="mode">
                {{ $t(`modelBilling.mode.${mode}`) }}
              </SelectItem>
            </SelectContent>
          </Select>
          <p class="text-xs leading-5 text-gray-500">
            {{ $t(`modelBilling.modeHelp.${quickStart.billing_mode}`) }}
          </p>
          <p class="text-xs leading-5 text-gray-500">
            {{ $t("modelBilling.futureOnlyHelp") }}
          </p>
        </div>

        <div v-if="!editingData.id" class="space-y-1.5 sm:col-span-2">
          <Label for="provider_bootstrap_api_key_description" class="text-gray-700">
            {{ $t("providerEditPage.quickStart.labelApiKeyDescription") }}
          </Label>
          <Input
            id="provider_bootstrap_api_key_description"
            v-model="quickStart.api_key_description"
            :placeholder="$t('providerEditPage.quickStart.placeholderApiKeyDescription')"
          />
          <p class="text-xs leading-5 text-gray-500">
            {{ $t("providerEditPage.credentials.providerOwnership") }}
          </p>
        </div>
      </div>
    </div>

    <div v-if="!editingData.id" class="space-y-4 rounded-lg border border-gray-200 p-3.5 sm:p-4">
      <div>
        <h3 class="text-sm font-semibold text-gray-900">
          {{ $t("providerEditPage.sections.initialSource.title") }}
        </h3>
        <p class="mt-1 text-xs leading-5 text-gray-500">
          {{ $t("providerEditPage.sections.initialSource.description") }}
        </p>
      </div>

      <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <div class="space-y-1.5">
          <Label for="provider_bootstrap_profile_type" class="text-gray-700">
            {{ $t("providerEditPage.labelProfileType") }}
            <span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Select v-model="quickStart.profile_type">
            <SelectTrigger id="provider_bootstrap_profile_type" class="w-full">
              <SelectValue :placeholder="$t('providerEditPage.placeholderProfileType')" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem v-for="profile in providerProfileTypes" :key="profile" :value="profile">
                {{ profile }}
              </SelectItem>
            </SelectContent>
          </Select>
        </div>

        <div class="space-y-1.5">
          <Label
            :id="sourceSupportsReportedCostProfile(quickStart.profile_type) ? undefined : 'bootstrap-reported-cost-readonly-label'"
            :for="sourceSupportsReportedCostProfile(quickStart.profile_type) ? 'bootstrap_reported_cost_profile' : undefined"
            class="text-gray-700"
          >
            {{ $t("providerEditPage.sources.reportedCost.label") }}
          </Label>
          <Select
            v-if="sourceSupportsReportedCostProfile(quickStart.profile_type)"
            v-model="quickStart.reported_cost_profile"
          >
            <SelectTrigger id="bootstrap_reported_cost_profile" class="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem
                v-for="profile in reportedCostProfiles"
                :key="profile"
                :value="profile"
              >
                {{ reportedCostProfileLabel(profile) }}
              </SelectItem>
            </SelectContent>
          </Select>
          <div
            v-else
            aria-labelledby="bootstrap-reported-cost-readonly-label"
            class="flex h-9 items-center rounded-md border border-gray-200 bg-gray-50 px-3"
          >
            <span class="text-sm font-medium text-gray-600">
              {{ reportedCostProfileLabel("NONE") }}
            </span>
          </div>
          <p class="text-xs leading-5 text-gray-500">
            {{ $t("providerEditPage.sources.reportedCost.help") }}
          </p>
          <p
            v-if="!sourceSupportsReportedCostProfile(quickStart.profile_type)"
            class="text-xs leading-5 text-gray-500"
          >
            {{ $t("providerEditPage.sources.reportedCost.compatibleOnly") }}
          </p>
        </div>

        <div class="space-y-1.5 sm:col-span-2">
          <Label for="provider_bootstrap_base_url" class="text-gray-700">
            {{ $t("providerEditPage.labelBaseUrl") }}
            <span v-if="!sourceBaseUrlMayBeEmpty(quickStart.profile_type)" class="ml-0.5 text-red-500">*</span>
          </Label>
          <Input
            id="provider_bootstrap_base_url"
            v-model="quickStart.base_url"
            class="font-mono text-sm"
            :placeholder="sourceBaseUrlMayBeEmpty(quickStart.profile_type) ? $t('providerEditPage.sources.officialDefaultPlaceholder') : ''"
          />
          <p v-if="sourceBaseUrlMayBeEmpty(quickStart.profile_type)" class="text-xs leading-5 text-gray-500">
            {{ $t("providerEditPage.sources.officialDefaultHelp") }}
          </p>
        </div>

        <div
          v-for="operation in operationRows"
          :key="operation.key"
          class="space-y-3 rounded-lg border border-gray-200 bg-gray-50/40 p-3.5 sm:col-span-2"
        >
          <div class="flex items-center justify-between gap-4">
            <div>
              <Label :for="`quick-source-${operation.key}`" class="cursor-pointer text-gray-700">
                {{ $t(`providerEditPage.sources.operations.${operation.key}.label`) }}
              </Label>
              <p class="mt-1 text-xs leading-5 text-gray-500">
                {{ $t(`providerEditPage.sources.operations.${operation.key}.help`) }}
              </p>
            </div>
            <Switch :id="`quick-source-${operation.key}`" v-model="quickStart[operation.enabledKey]" />
          </div>
          <Label :for="`quick-source-path-${operation.key}`" class="text-xs text-gray-600">
            {{ $t("providerEditPage.sources.operationPathOverride") }}
          </Label>
          <Input
            :id="`quick-source-path-${operation.key}`"
            v-model="quickStart[operation.pathKey]"
            class="font-mono text-sm"
            :placeholder="$t('providerEditPage.sources.operationPathPlaceholder')"
          />
        </div>
      </div>

      <div class="flex items-center justify-between rounded-lg border border-gray-200 bg-white p-3.5">
        <Label for="provider_quick_start_proxy" class="cursor-pointer text-gray-700">
          {{ $t("providerEditPage.labelUseProxy") }}
        </Label>
        <Switch id="provider_quick_start_proxy" v-model="quickStart.use_proxy" />
      </div>
    </div>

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

    <div class="border-t border-gray-100 pt-4">
      <div class="flex flex-col gap-1 sm:flex-row sm:items-start sm:justify-between">
        <div class="min-w-0">
          <h3 class="text-sm font-semibold text-gray-900">
            {{ $t("providerEditPage.preview.title") }}
          </h3>
        </div>
        <Badge variant="outline" class="w-fit font-mono text-[10px] uppercase tracking-wider">
          {{ $t("providerEditPage.preview.finalValues") }}
        </Badge>
      </div>
      <dl class="mt-4 grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div class="space-y-1">
          <dt class="text-[11px] font-medium uppercase tracking-wide text-gray-500">
            {{ $t("providerEditPage.preview.providerName") }}
          </dt>
          <dd class="break-all font-mono text-sm text-gray-800">
            {{ preview.provider_name }}
          </dd>
        </div>
        <div class="space-y-1">
          <dt class="text-[11px] font-medium uppercase tracking-wide text-gray-500">
            {{ $t("providerEditPage.preview.providerKey") }}
          </dt>
          <dd class="break-all font-mono text-sm text-gray-800">
            {{ preview.provider_key }}
          </dd>
        </div>
      </dl>
    </div>

    <div class="flex flex-col gap-2 border-t border-gray-100 pt-4 sm:flex-row sm:justify-end">
      <template v-if="editingData.id">
        <Button
          variant="default"
          class="w-full sm:w-auto"
          :disabled="isSubmitting"
          @click="handleUpdateProvider()"
        >
          <Loader2 v-if="pendingAction === 'save'" class="mr-1.5 h-4 w-4 animate-spin" />
          <span v-else>{{ $t("providerEditPage.buttonUpdateBaseInfo") }}</span>
          <span v-if="pendingAction === 'save'">{{ $t("common.saving") }}</span>
        </Button>
      </template>
      <template v-else>
        <Button
          variant="outline"
          class="w-full sm:w-auto"
          :disabled="isSubmitting"
          @click="handleBootstrap(false)"
        >
          <Loader2 v-if="pendingAction === 'save'" class="mr-1.5 h-4 w-4 animate-spin" />
          <span v-else>{{ $t("providerEditPage.buttonSaveOnly") }}</span>
          <span v-if="pendingAction === 'save'">{{ $t("common.saving") }}</span>
        </Button>
        <Button
          variant="default"
          class="w-full sm:w-auto"
          :disabled="isSubmitting"
          @click="handleBootstrap(true)"
        >
          <Loader2 v-if="pendingAction === 'test'" class="mr-1.5 h-4 w-4 animate-spin" />
          <span v-else>{{ $t("providerEditPage.buttonSaveAndTest") }}</span>
          <span v-if="pendingAction === 'test'">{{ $t("common.saving") }}</span>
        </Button>
      </template>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import * as providerService from "@/services/providers";
import { useProviderStore } from "@/store/providerStore";
import { useAuthStore } from "@/store/authStore";
import { toastController } from "@/services/uiFeedback";
import SectionHeader from "@/components/SectionHeader.vue";
import ProviderBalanceQueryForm from "./ProviderBalanceQueryForm.vue";
import type { EditingProviderData } from "../types";
import type {
  ProviderBalanceQueryOptions,
  ProviderBootstrapResponse,
  ReportedCostProfile,
} from "@/services/types";
import type {
  ProviderBalanceQueryValidationIssue,
  ProviderBootstrapFormState,
} from "../composables/providerEditState";
import {
  buildProviderBalanceQueryMutation,
  buildProviderUpdatePayload,
  createProviderBalanceQueryFormState,
  createProviderBootstrapFormState,
  buildProviderBootstrapPayload,
  buildProviderBootstrapPreview,
  hydrateEditingProviderDataFromBootstrap,
  isProviderRevisionConflict,
  normalizeBootstrapCheckResult,
  providerUpdateErrorMessage,
  rebaseProviderBalanceQueryFormState,
  resetProviderBalanceQueryFormState,
  syncProviderBootstrapFormState,
  validateProviderBalanceQueryFormState,
} from "../composables/providerEditState";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Loader2 } from "lucide-vue-next";
import {
  applySourceProfileDefaults,
  providerProfileTypes,
  reportedCostProfiles,
  sourceBaseUrlMayBeEmpty,
  sourceSupportsOperation,
  sourceSupportsReportedCostProfile,
} from "../composables/sourceProfileContract";
import { MODEL_BILLING_MODES } from "@/pages/model/composables/modelBillingViewModel";

const providerApiKeyModes = ["QUEUE", "RANDOM"];

const { t: $t } = useI18n();
const providerStore = useProviderStore();
const authStore = useAuthStore();
const editingData = defineModel<EditingProviderData>("editingData", {
  required: true,
});

const reportedCostProfileLabel = (profile: ReportedCostProfile) =>
  $t(`providerEditPage.sources.reportedCost.options.${profile}`);

const quickStart = reactive<ProviderBootstrapFormState>(
  createProviderBootstrapFormState(editingData.value),
);
const balanceQueryState = reactive(
  createProviderBalanceQueryFormState(editingData.value.balance_query_config),
);
const balanceQueryOptions = ref<ProviderBalanceQueryOptions | null>(null);
const balanceQueryOptionsLoading = ref(false);
const balanceQueryOptionsError = ref(false);
const balanceQueryValidationIssue = ref<ProviderBalanceQueryValidationIssue | null>(
  null,
);
const balanceQueryBackendError = ref<string | null>(null);
let balanceOptionsRequestEpoch = 0;

const isSubmitting = ref(false);
const pendingAction = ref<"save" | "test" | null>(null);
const operationRows = computed(() =>
  [
    { key: "chatCompletions", operation: "chat_completions", enabledKey: "chat_completions_enabled", pathKey: "chat_completions_path_override" },
    { key: "embeddings", operation: "embeddings", enabledKey: "embeddings_enabled", pathKey: "embeddings_path_override" },
    { key: "rerank", operation: "rerank", enabledKey: "rerank_enabled", pathKey: "rerank_path_override" },
  ].filter((item) => sourceSupportsOperation(
    quickStart.profile_type,
    item.operation as "chat_completions" | "embeddings" | "rerank",
  )) as Array<{
    key: string;
    enabledKey: "chat_completions_enabled" | "embeddings_enabled" | "rerank_enabled";
    pathKey: "chat_completions_path_override" | "embeddings_path_override" | "rerank_path_override";
  }>,
);

watch(
  () => quickStart.profile_type,
  (profile, previous) => {
    if (!editingData.value.id && profile !== previous) {
      applySourceProfileDefaults(quickStart, profile);
    }
  },
);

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

const loadBalanceQueryOptions = async () => {
  if (!editingData.value.id || balanceQueryOptionsLoading.value) return;
  const requestEpoch = ++balanceOptionsRequestEpoch;
  balanceQueryOptionsLoading.value = true;
  balanceQueryOptionsError.value = false;
  try {
    const options = await providerService.getProviderBalanceQueryOptions();
    if (requestEpoch === balanceOptionsRequestEpoch) {
      balanceQueryOptions.value = options;
    }
  } catch {
    if (requestEpoch === balanceOptionsRequestEpoch) {
      balanceQueryOptions.value = null;
      balanceQueryOptionsError.value = true;
    }
  } finally {
    if (requestEpoch === balanceOptionsRequestEpoch) {
      balanceQueryOptionsLoading.value = false;
    }
  }
};

watch(
  () => editingData.value.id,
  (providerId) => {
    resetProviderBalanceQueryFormState(
      balanceQueryState,
      editingData.value.balance_query_config,
    );
    balanceQueryValidationIssue.value = null;
    balanceQueryBackendError.value = null;
    if (providerId) void loadBalanceQueryOptions();
  },
  { immediate: true },
);

const resetBalanceQueryDraft = () => {
  resetProviderBalanceQueryFormState(balanceQueryState);
  balanceQueryValidationIssue.value = null;
  balanceQueryBackendError.value = null;
};

watch(
  editingData,
  (data) => {
    syncProviderBootstrapFormState(quickStart, data);
  },
  { immediate: true },
);

const preview = computed(() =>
  buildProviderBootstrapPreview(quickStart, {
    provider_name: quickStart.provider_name,
    provider_key: quickStart.provider_key,
  }),
);

const syncHydratedIdentity = (response: ProviderBootstrapResponse) => {
  const data = editingData.value;
  if (!data) return;

  syncProviderBootstrapFormState(quickStart, data);
  quickStart.provider_name = response.provider_name || data.name || quickStart.provider_name;
  quickStart.provider_key = response.provider_key || data.provider_key || quickStart.provider_key;
};

const handleBootstrap = async (saveAndTest: boolean) => {
  if (isSubmitting.value) return;

  const data = editingData.value;
  if (!data) return;

  if (!quickStart.profile_type.trim()) {
    toastController.warn($t("providerEditPage.alert.profileTypeRequired"));
    return;
  }
  if (!sourceBaseUrlMayBeEmpty(quickStart.profile_type) && !quickStart.base_url.trim()) {
    toastController.warn($t("providerEditPage.alert.baseUrlRequired"));
    return;
  }
  if (!quickStart.provider_key.trim()) {
    toastController.warn($t("providerEditPage.alert.providerKeyRequired"));
    return;
  }
  if (!quickStart.api_key.trim()) {
    toastController.warn($t("providerEditPage.alert.apiKeyRequired"));
    return;
  }
  if (!quickStart.public_name.trim()) {
    toastController.warn($t("providerEditPage.alert.modelNameRequired"));
    return;
  }

  const payload = buildProviderBootstrapPayload(quickStart, saveAndTest);

  isSubmitting.value = true;
  pendingAction.value = saveAndTest ? "test" : "save";

  try {
    const response = await providerService.bootstrapProvider(payload);
    hydrateEditingProviderDataFromBootstrap(data, response);
    syncHydratedIdentity(response);

    const checkResult = normalizeBootstrapCheckResult(response.check_result);
    void providerStore.fetchProviders().catch(() => undefined);

    if (saveAndTest && response.check_result?.status === "check_skipped") {
      toastController.warn(
        $t("providerEditPage.alert.bootstrapSaveAndTestSkipped", {
          reason: response.check_result.message,
        }),
      );
      return;
    }

    if (saveAndTest && checkResult && !checkResult.ok) {
      toastController.error(
        $t("providerEditPage.alert.bootstrapSaveAndTestFailed", {
          error: checkResult.message || $t("common.unknownError"),
        }),
      );
      return;
    }

    if (saveAndTest) {
      toastController.success($t("providerEditPage.alert.bootstrapSaveAndTestSuccess"));
    } else {
      toastController.success($t("providerEditPage.alert.bootstrapSaveSuccess"));
    }
  } catch (error) {
    toastController.error(
      $t("providerEditPage.alert.bootstrapFailed", {
        error: (error as Error).message || $t("common.unknownError"),
      }),
    );
  } finally {
    payload.credential_secret = "";
    quickStart.api_key = "";
    isSubmitting.value = false;
    pendingAction.value = null;
  }
};

const handleUpdateProvider = async () => {
  const data = editingData.value;
  if (!data?.id || isSubmitting.value) return;
  const providerName = quickStart.provider_name?.trim() ?? "";

  if (!providerName) {
    toastController.warn($t("providerEditPage.alert.nameRequired"));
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
      toastController.warn(
        $t(`providerEditPage.balanceQuery.validation.${issue.code}`),
      );
      return;
    }
  }

  isSubmitting.value = true;
  pendingAction.value = "save";

  try {
    const updated = await providerService.updateProvider(
      data.id,
      buildProviderUpdatePayload(data, quickStart, balanceQueryMutation),
    );
    data.revision = updated.revision;
    data.name = updated.name;
    data.provider_key = updated.provider_key;
    data.is_enabled = updated.is_enabled;
    data.credential_selection_mode = updated.credential_selection_mode;
    data.balance_query_config = updated.balance_query_config
      ? { ...updated.balance_query_config }
      : null;
    data.upstream_sources = updated.upstream_sources.map((source) => ({ ...source }));
    syncProviderBootstrapFormState(quickStart, data);
    resetProviderBalanceQueryFormState(
      balanceQueryState,
      data.balance_query_config,
    );

    void providerStore.fetchProviders().catch(() => undefined);
    providerStore.notifyBalanceConfigurationChanged(data.id);
    toastController.success($t("providerEditPage.alert.baseInfoUpdateSuccess"));
  } catch (error) {
    const operatorError = providerUpdateErrorMessage(
      error,
      $t("common.unknownError"),
    );
    if (balanceQueryMutation !== undefined) {
      if (isProviderRevisionConflict(error)) {
        const refreshed = await refreshProviderAfterRevisionConflict(data);
        balanceQueryBackendError.value = $t(
          refreshed
            ? "providerEditPage.balanceQuery.revisionConflict"
            : "providerEditPage.balanceQuery.conflictRefreshFailed",
        );
      } else {
        balanceQueryBackendError.value = $t(
          "providerEditPage.balanceQuery.saveFailed",
          {
            error: operatorError,
          },
        );
      }
    }
    toastController.error(
      $t("providerEditPage.alert.baseInfoSaveFailed", {
        error: balanceQueryBackendError.value || operatorError,
      }),
    );
  } finally {
    isSubmitting.value = false;
    pendingAction.value = null;
  }
};

const refreshProviderAfterRevisionConflict = async (data: EditingProviderData) => {
  if (!data.id) return false;
  try {
    const latest = await providerService.getProviderDetail(data.id);
    data.revision = latest.provider.revision;
    data.name = latest.provider.name;
    data.provider_key = latest.provider.provider_key;
    data.is_enabled = latest.provider.is_enabled;
    data.credential_selection_mode = latest.provider.credential_selection_mode;
    data.balance_query_config = latest.provider.balance_query_config
      ? { ...latest.provider.balance_query_config }
      : null;
    data.upstream_sources = latest.provider.upstream_sources.map((source) => ({
      ...source,
    }));
    syncProviderBootstrapFormState(quickStart, data);
    rebaseProviderBalanceQueryFormState(
      balanceQueryState,
      data.balance_query_config,
    );
    void providerStore.fetchProviders().catch(() => undefined);
    return true;
  } catch {
    return false;
  }
};

const clearBootstrapSecret = () => {
  quickStart.api_key = "";
};

watch(
  () => editingData.value.id,
  () => clearBootstrapSecret(),
);
watch(
  () => authStore.lifecycle,
  (lifecycle) => {
    if (lifecycle === "anonymous") clearBootstrapSecret();
  },
);
onBeforeUnmount(() => {
  balanceOptionsRequestEpoch += 1;
  clearBootstrapSecret();
});

</script>
