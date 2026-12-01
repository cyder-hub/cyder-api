<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";

import { Checkbox } from "@/components/ui/checkbox";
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
import type { ChannelType, ModelCapability, ModelSummaryItem } from "@/services/types";
import {
  MODEL_CAPABILITIES,
  setModelCapability,
} from "../composables/modelCapabilities";
import type { EditingModelData } from "../types";
import { modelCallingName, modelNameError, setCustomCallName, setMainModelName } from "../composables/modelNameState";

const props = defineProps<{ models: ModelSummaryItem[]; channelType?: ChannelType; providerKey: string }>();
const editingData = defineModel<EditingModelData>("editingData", { required: true });
const { t } = useI18n();
const nameError = computed(() => modelNameError(editingData.value));
const mainName = computed({
  get: () => editingData.value.upstream_model_name,
  set: (value: string) => Object.assign(editingData.value, setMainModelName(editingData.value, value)),
});
function toggleCustomName(enabled: boolean | "indeterminate"): void {
  Object.assign(editingData.value, setCustomCallName(editingData.value, enabled === true));
}

const toolCandidates = computed(() =>
  props.models
    .filter(
      (model) =>
        model.provider_id === editingData.value.provider_id &&
        model.is_enabled &&
        model.capabilities.includes("HOSTED_IMAGE_TOOL"),
    )
    .sort((left, right) => left.public_name.localeCompare(right.public_name)),
);

const selectedTool = computed({
  get: () => String(editingData.value.default_image_tool_model_id ?? "NONE"),
  set: (value: string) => {
    editingData.value.default_image_tool_model_id =
      value === "NONE" ? null : Number(value);
  },
});

function selected(capability: ModelCapability): boolean {
  return editingData.value.capabilities.includes(capability);
}

function toggle(capability: ModelCapability, value: boolean | "indeterminate"): void {
  editingData.value.capabilities = setModelCapability(
    editingData.value.capabilities,
    capability,
    value === true,
  );
}
</script>

<template>
  <section class="space-y-5">
    <div class="space-y-3 rounded-xl border border-gray-200/80 bg-white p-4">
      <div class="grid gap-1.5">
        <Label for="upstream_model_name" class="text-gray-700">
          {{ t("modelEditPage.labelModelName") }}<span class="ml-0.5 text-red-500">*</span>
        </Label>
        <Input id="upstream_model_name" v-model="mainName" class="font-mono text-sm" :aria-invalid="Boolean(mainName && nameError)" aria-describedby="model-name-error" />
      </div>
      <div class="flex items-center gap-2.5 pt-0.5">
        <Checkbox id="custom-call-name" :model-value="editingData.custom_call_name" @update:model-value="toggleCustomName" />
        <Label for="custom-call-name" class="cursor-pointer text-sm text-gray-700">{{ t("modelNaming.custom") }}</Label>
      </div>
      <div v-if="editingData.custom_call_name" class="grid gap-1.5">
        <Label for="public_name" class="text-gray-700">
          {{ t("modelNaming.public") }}<span class="ml-0.5 text-red-500">*</span>
        </Label>
        <Input id="public_name" v-model="editingData.public_name" class="font-mono text-sm" :aria-invalid="Boolean(nameError)" aria-describedby="model-name-error" />
      </div>
      <p class="rounded-lg border border-gray-200/70 bg-gray-50/70 px-3 py-2 break-all text-xs text-gray-600">
        {{ t("modelNaming.preview") }}: <code class="font-mono font-medium text-gray-900">{{ modelCallingName(providerKey, editingData) }}</code>
      </p>
      <p v-if="nameError && (mainName || editingData.public_name)" id="model-name-error" role="alert" class="text-xs text-red-700">{{ t(`modelNaming.errors.${nameError}`) }}</p>
    </div>

    <fieldset class="space-y-3 rounded-xl border border-gray-200/80 bg-white p-4">
      <legend class="text-sm font-semibold text-gray-900">
        {{ t("modelCapabilities.title") }}
      </legend>
      <p class="text-xs leading-5 text-gray-500">{{ t("modelCapabilities.help") }}</p>
      <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
        <label
          v-for="capability in MODEL_CAPABILITIES"
          :key="capability"
          class="flex min-h-12 cursor-pointer items-start gap-3 rounded-lg border p-3 transition-colors"
          :class="selected(capability) ? 'border-gray-900/25 bg-gray-50/90' : 'border-gray-200/80 bg-white hover:border-gray-300'"
        >
          <Checkbox
            class="mt-0.5"
            :model-value="selected(capability)"
            @update:model-value="toggle(capability, $event)"
          />
          <span class="min-w-0">
            <span class="block text-sm font-medium text-gray-900">
              {{ t(`modelCapabilities.items.${capability}.label`) }}
            </span>
            <span class="mt-0.5 block text-xs leading-5 text-gray-500">
              {{ t(`modelCapabilities.items.${capability}.help`) }}
            </span>
          </span>
        </label>
      </div>
      <p
        v-if="selected('CONVERSATION_IMAGE_OUTPUT')"
        class="rounded-md bg-gray-50 px-3 py-2 text-xs leading-5 text-gray-600"
      >
        {{ t("modelCapabilities.conversationDependency") }}
      </p>
    </fieldset>

    <div class="space-y-3 rounded-xl border border-gray-200/80 bg-white p-4">
      <div class="grid gap-1.5">
        <div class="flex items-center gap-1.5">
          <Label for="default-image-tool" class="text-gray-700">
            {{ t("modelCapabilities.defaultTool") }}
          </Label>
          <HelpHint :label="$t('common.details')" :content="t(channelType === 'XAI' ? 'modelCapabilities.xaiDefaultToolHelp' : 'modelCapabilities.defaultToolHelp')" />
        </div>
        <Select v-model="selectedTool">
          <SelectTrigger id="default-image-tool" class="w-full">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="NONE">{{ t("modelCapabilities.noDefaultTool") }}</SelectItem>
            <SelectItem
              v-for="model in toolCandidates"
              :key="model.id"
              :value="String(model.id)"
            >
              {{ model.public_name }}
            </SelectItem>
          </SelectContent>
        </Select>
      </div>

      <div class="grid gap-2.5 pt-1 sm:grid-cols-2">
        <div class="flex items-center justify-between rounded-lg border border-gray-200/80 bg-gray-50/50 px-3.5 py-3">
          <Label for="is_enabled" class="cursor-pointer text-sm font-medium text-gray-800">
            {{ t("modelEditPage.labelEnabled") }}
          </Label>
          <Switch id="is_enabled" v-model="editingData.is_enabled" />
        </div>
        <div class="flex items-center justify-between gap-3 rounded-lg border border-gray-200/80 bg-gray-50/50 px-3.5 py-3">
          <div class="flex min-w-0 items-center gap-1.5">
            <Label for="is_direct_access_enabled" class="cursor-pointer text-sm font-medium text-gray-800">
              {{ t("modelEditPage.labelDirectAccess") }}
            </Label>
            <HelpHint :label="$t('common.details')" :content="t('modelCapabilities.directAccessHelp')" />
          </div>
          <Switch
            id="is_direct_access_enabled"
            v-model="editingData.direct_access_enabled"
            class="shrink-0"
          />
        </div>
      </div>
    </div>
  </section>
</template>
