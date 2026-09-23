<script setup lang="ts">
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

const props = defineProps<{ models: ModelSummaryItem[]; channelType?: ChannelType }>();
const editingData = defineModel<EditingModelData>("editingData", { required: true });
const { t } = useI18n();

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
  <section class="space-y-6">
    <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
      <div class="grid gap-1.5">
        <Label for="public_name" class="text-gray-700">
          {{ t("modelEditPage.labelModelName") }}<span class="ml-0.5 text-red-500">*</span>
        </Label>
        <Input id="public_name" v-model="editingData.public_name" />
      </div>
      <div class="grid gap-1.5">
        <Label for="upstream_model_name" class="text-gray-700">
          {{ t("modelEditPage.labelRealModelName") }}<span class="ml-0.5 text-red-500">*</span>
        </Label>
        <Input id="upstream_model_name" v-model="editingData.upstream_model_name" />
      </div>
    </div>

    <fieldset class="space-y-3">
      <legend class="text-sm font-medium text-gray-900">
        {{ t("modelCapabilities.title") }}
      </legend>
      <p class="text-xs leading-5 text-gray-500">{{ t("modelCapabilities.help") }}</p>
      <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
        <label
          v-for="capability in MODEL_CAPABILITIES"
          :key="capability"
          class="flex min-h-12 cursor-pointer items-start gap-3 rounded-lg border border-gray-200 p-3"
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
        class="text-xs leading-5 text-gray-500"
      >
        {{ t("modelCapabilities.conversationDependency") }}
      </p>
    </fieldset>

    <div class="grid gap-1.5">
      <Label for="default-image-tool" class="text-gray-700">
        {{ t("modelCapabilities.defaultTool") }}
      </Label>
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
      <p class="text-xs leading-5 text-gray-500">
        {{ t(channelType === "XAI" ? "modelCapabilities.xaiDefaultToolHelp" : "modelCapabilities.defaultToolHelp") }}
      </p>
    </div>

    <div class="flex items-center justify-between rounded-lg border border-gray-200 p-3.5">
      <Label for="is_enabled" class="cursor-pointer text-gray-700">
        {{ t("modelEditPage.labelEnabled") }}
      </Label>
      <Switch id="is_enabled" v-model="editingData.is_enabled" />
    </div>
    <div class="flex items-center justify-between gap-4 rounded-lg border border-gray-200 p-3.5">
      <div class="min-w-0">
        <Label for="is_direct_access_enabled" class="cursor-pointer text-gray-700">
          {{ t("modelEditPage.labelDirectAccess") }}
        </Label>
        <p class="mt-1 text-xs leading-5 text-gray-500">
          {{ t("modelCapabilities.directAccessHelp") }}
        </p>
      </div>
      <Switch
        id="is_direct_access_enabled"
        v-model="editingData.direct_access_enabled"
        class="shrink-0"
      />
    </div>
  </section>
</template>
