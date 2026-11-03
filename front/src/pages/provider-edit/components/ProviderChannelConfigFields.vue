<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import { Field, FieldError, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import type { ChannelApiId, ChannelDefinition, ChannelType } from "@/services/types";
import type {
  ChannelConfigDraft,
  ChannelConfigValidationIssue,
} from "../composables/channelContract";
import { defaultGenerationApi } from "../composables/channelContract";

const props = defineProps<{
  definitions: ChannelDefinition[];
  validationIssue?: ChannelConfigValidationIssue | null;
}>();
const emit = defineEmits<{ channelChange: [channelType: ChannelType] }>();
const draft = defineModel<ChannelConfigDraft>({ required: true });
const { t } = useI18n();

const definition = computed(
  () =>
    props.definitions.find(
      (candidate) => candidate.channel_type === draft.value.channel_type,
    ) ?? null,
);
const defaultApi = computed(() =>
  definition.value ? defaultGenerationApi(definition.value, draft.value.generation_api_policy) : null,
);
const generationApis = computed(() => definition.value?.apis.filter((api) => api.operations.includes("CONVERSATION")) ?? []);
const usesDeploymentRoot = computed(
  () => definition.value?.config_shape === "DEPLOYMENT_ROOT",
);
const declaresParameterSupportOption = computed(
  () => definition.value?.options_shape === "OPENROUTER_PARAMETER_SUPPORT",
);
const declaresFixedSessionOption = computed(
  () => definition.value?.options_shape === "OPENCODE_GO_FIXED_SESSION",
);
const requiresBaseUrl = computed(
  () =>
    definition.value?.config_shape === "COMPATIBLE_API_ROOT" ||
    usesDeploymentRoot.value,
);
function setApiEnabled(id: ChannelApiId, enabled: boolean): void {
  const disabled = draft.value.generation_api_policy.disabled_apis;
  draft.value.generation_api_policy.disabled_apis = enabled
    ? disabled.filter((item) => item !== id)
    : [...new Set([...disabled, id])];
}

function updateChannelType(value: unknown): void {
  if (typeof value !== "string") return;
  emit("channelChange", value as ChannelType);
}
</script>

<template>
  <div class="space-y-4">
    <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
      <div class="space-y-1.5 sm:col-span-2">
        <Label for="channel-type" class="text-gray-700">
          {{ t("providerEditPage.channel.type") }}
          <span class="ml-0.5 text-red-500">*</span>
        </Label>
        <Select :model-value="draft.channel_type" @update:model-value="updateChannelType">
          <SelectTrigger id="channel-type" class="w-full">
            <SelectValue :placeholder="t('providerEditPage.channel.typePlaceholder')" />
          </SelectTrigger>
          <SelectContent>
            <SelectGroup>
            <SelectItem
              v-for="item in definitions"
              :key="item.channel_type"
              :value="item.channel_type"
            >
              {{ t(`providerEditPage.channel.types.${item.channel_type}`) }}
            </SelectItem>
            </SelectGroup>
          </SelectContent>
        </Select>
      </div>

      <template v-if="definition?.config_shape === 'VERTEX_DEPLOYMENT'">
        <div class="space-y-1.5">
          <Label for="channel-project" class="text-gray-700">
            {{ t("providerEditPage.channel.project") }}
            <span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Input
            id="channel-project"
            v-model="draft.project"
            class="font-mono text-sm"
            autocomplete="off"
          />
          <p v-if="validationIssue?.field === 'project'" class="text-xs text-red-600">
            {{ t(`providerEditPage.channel.validation.${validationIssue.code}`) }}
          </p>
        </div>
        <div class="space-y-1.5">
          <Label for="channel-location" class="text-gray-700">
            {{ t("providerEditPage.channel.location") }}
            <span class="ml-0.5 text-red-500">*</span>
          </Label>
          <Input
            id="channel-location"
            v-model="draft.location"
            class="font-mono text-sm"
            autocomplete="off"
            placeholder="global"
          />
          <p v-if="validationIssue?.field === 'location'" class="text-xs text-red-600">
            {{ t(`providerEditPage.channel.validation.${validationIssue.code}`) }}
          </p>
        </div>
      </template>

      <div v-else class="space-y-1.5 sm:col-span-2">
        <Label for="channel-base-url" class="text-gray-700">
          {{
            t(
              usesDeploymentRoot
                ? "providerEditPage.channel.deploymentRoot"
                : "providerEditPage.channel.apiRoot",
            )
          }}
          <span
            v-if="requiresBaseUrl"
            class="ml-0.5 text-red-500"
          >*</span>
        </Label>
        <Input
          id="channel-base-url"
          v-model="draft.base_url"
          class="font-mono text-sm"
          autocomplete="url"
          :placeholder="definition?.default_base_url || t('providerEditPage.channel.apiRootPlaceholder')"
        />
        <p class="text-xs leading-5 text-gray-500">
          {{
            definition?.config_shape === "COMPATIBLE_API_ROOT"
              ? t("providerEditPage.channel.compatibleRootHelp")
              : usesDeploymentRoot
                ? t("providerEditPage.channel.deploymentRootHelp")
                : t("providerEditPage.channel.knownRootHelp")
          }}
        </p>
        <p v-if="validationIssue?.field === 'base_url'" class="text-xs text-red-600">
          {{ t(`providerEditPage.channel.validation.${validationIssue.code}`) }}
        </p>
      </div>
    </div>

    <fieldset v-if="generationApis.length" class="flex flex-col gap-3 border-t border-gray-100 pt-4">
      <legend class="text-sm font-medium text-gray-900">{{ t("providerEditPage.channel.generationPolicy") }}</legend>
      <template v-if="generationApis.length > 1">
        <Label for="channel-default-api">{{ t("providerEditPage.channel.defaultApi") }}</Label>
        <Select v-model="draft.generation_api_policy.default_api">
          <SelectTrigger id="channel-default-api" class="w-full" :aria-invalid="validationIssue?.field === 'default_api'" aria-describedby="channel-policy-error">
            <SelectValue />
          </SelectTrigger>
          <SelectContent><SelectGroup>
            <SelectItem v-for="api in generationApis" :key="api.id" :value="api.id">
              {{ t(`providerEditPage.channel.apis.${api.id}`) }}
            </SelectItem>
          </SelectGroup></SelectContent>
        </Select>
        <div v-for="api in generationApis" :key="api.id" class="flex min-h-11 items-center justify-between gap-3 rounded-lg border border-gray-200 p-3.5">
          <Label :for="`channel-api-${api.id}`" class="cursor-pointer text-gray-700">{{ t(`providerEditPage.channel.apis.${api.id}`) }}</Label>
          <Switch :id="`channel-api-${api.id}`" :model-value="!draft.generation_api_policy.disabled_apis.includes(api.id)" @update:model-value="setApiEnabled(api.id, $event)" :aria-invalid="validationIssue?.field === 'disabled_apis'" aria-describedby="channel-policy-error" />
        </div>
      </template>
      <div v-else class="flex min-h-11 items-center justify-between gap-3">
        <Label :for="`channel-api-${generationApis[0]!.id}`" class="text-sm text-gray-700">{{ t(`providerEditPage.channel.apis.${generationApis[0]!.id}`) }}</Label>
        <Switch v-if="draft.generation_api_policy.disabled_apis.includes(generationApis[0]!.id)" :id="`channel-api-${generationApis[0]!.id}`" :model-value="false" @update:model-value="setApiEnabled(generationApis[0]!.id, $event)" :aria-label="t('providerEditPage.channel.enableApi')" />
      </div>
      <p v-if="validationIssue?.field === 'default_api' || validationIssue?.field === 'disabled_apis'" id="channel-policy-error" role="alert" class="text-xs text-red-600">
        {{ t(`providerEditPage.channel.validation.${validationIssue.code}`) }}
      </p>
    </fieldset>

    <div class="flex items-center justify-between rounded-lg border border-gray-200 p-3.5">
      <div>
        <Label for="channel-use-proxy" class="cursor-pointer text-gray-700">
          {{ t("providerEditPage.labelUseProxy") }}
        </Label>
        <HelpHint :label="$t('common.details')" :content="t('providerEditPage.channel.proxyHelp')" />
      </div>
      <Switch id="channel-use-proxy" v-model="draft.use_proxy" />
    </div>

    <FieldGroup v-if="declaresFixedSessionOption">
      <Field :data-invalid="validationIssue?.field === 'fixed_session_id' || undefined">
        <div class="flex items-center gap-1.5">
          <FieldLabel for="channel-fixed-session">{{ t("providerEditPage.channel.options.fixedSessionId") }}</FieldLabel>
          <HelpHint :label="$t('common.details')" :content="t('providerEditPage.channel.options.fixedSessionIdHelp')" />
        </div>
        <Input id="channel-fixed-session" v-model="draft.options.fixed_session_id" autocomplete="off" :aria-invalid="validationIssue?.field === 'fixed_session_id'" :aria-describedby="validationIssue?.field === 'fixed_session_id' ? 'channel-fixed-session-error' : undefined" />
        <FieldError v-if="validationIssue?.field === 'fixed_session_id'" id="channel-fixed-session-error">
          {{ t(`providerEditPage.channel.validation.${validationIssue.code}`) }}
        </FieldError>
      </Field>
    </FieldGroup>

    <div
      v-if="declaresParameterSupportOption"
      class="flex min-h-11 items-start justify-between gap-3 rounded-lg border border-gray-200 p-3.5"
    >
      <div>
        <Label for="channel-enforce-parameter-support" class="cursor-pointer text-gray-700">
          {{ t("providerEditPage.channel.options.enforceParameterSupport") }}
        </Label>
        <HelpHint :label="$t('common.details')" :content="t('providerEditPage.channel.options.enforceParameterSupportHelp')" />
      </div>
      <Switch
        id="channel-enforce-parameter-support"
        v-model="draft.options.enforce_parameter_support"
        aria-describedby="channel-enforce-parameter-support-help"
      />
    </div>

    <dl v-if="definition" class="grid grid-cols-1 gap-3 border-t border-gray-100 pt-4 sm:grid-cols-2">
      <div>
        <dt class="text-xs text-gray-500">{{ t("providerEditPage.channel.credentialForm") }}</dt>
        <dd class="mt-1 text-sm text-gray-900">
          {{ t(`providerEditPage.channel.credentials.${definition.credential_form}`) }}
        </dd>
      </div>
      <div>
        <dt class="text-xs text-gray-500">{{ t("providerEditPage.channel.defaultCheckApi") }}</dt>
        <dd class="mt-1 font-mono text-xs text-gray-700">
          {{ defaultApi ? t(`providerEditPage.channel.apis.${defaultApi.id}`) : "" }}
        </dd>
      </div>
      <div class="sm:col-span-2">
        <dt class="text-xs text-gray-500">{{ t("providerEditPage.channel.availableApis") }}</dt>
        <dd class="mt-2 flex flex-wrap gap-1.5">
          <Badge v-for="api in definition.apis" :key="api.id" variant="outline" class="font-mono text-xs data-[disabled=true]:opacity-50" :data-disabled="draft.generation_api_policy.disabled_apis.includes(api.id)">
            {{ t(`providerEditPage.channel.apis.${api.id}`) }}
          </Badge>
        </dd>
      </div>
    </dl>
  </div>
</template>
