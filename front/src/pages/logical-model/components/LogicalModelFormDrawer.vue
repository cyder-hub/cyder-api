<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { AlertTriangle, Loader2, Save } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Drawer,
  DrawerContent,
  DrawerDescription,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useAppI18n } from "@/i18n";
import type {
  LogicalModelDetail,
  ModelSummaryItem,
  ProviderSummaryItem,
} from "@/services/types";
import type {
  LogicalModelFormDraft,
  LogicalModelFormErrorCode,
  LogicalModelFormErrors,
  LogicalModelFormMode,
} from "../composables/logicalModelForm";

const props = defineProps<{
  open: boolean;
  mode: LogicalModelFormMode;
  detail: LogicalModelDetail | null;
  saving: boolean;
  serverError: string | null;
  targetError: string | null;
  errors: LogicalModelFormErrors;
  models: ModelSummaryItem[];
  providers: ProviderSummaryItem[];
}>();
const draft = defineModel<LogicalModelFormDraft>("draft", { required: true });
const emit = defineEmits<{ close: []; submit: [] }>();
const { t } = useAppI18n();
const isDesktop = useMediaQuery("(min-width: 768px)");
const formElement = ref<HTMLFormElement | null>(null);
const serverErrorElement = ref<HTMLElement | null>(null);

const selectedModel = computed(() =>
  props.models.find((model) => String(model.id) === draft.value.target_model_id),
);
const selectedProvider = computed(() => {
  const providerId = selectedModel.value?.provider_id ?? props.detail?.target.provider.id;
  return props.providers.find((provider) => provider.id === providerId);
});
const targetHasWarning = computed(() => {
  if (props.mode === "edit" && props.detail) {
    return !props.detail.target.is_enabled || !props.detail.target.provider.is_enabled;
  }
  return Boolean(
    selectedModel.value &&
      (!selectedModel.value.is_enabled || selectedProvider.value?.is_enabled === false),
  );
});
const descriptionLength = computed(() => Array.from(draft.value.description).length);

function targetLabel(model: ModelSummaryItem): string {
  return `${model.public_name} · ${model.provider_name} · #${model.id}`;
}

function validationMessage(code: LogicalModelFormErrorCode): string {
  switch (code) {
    case "REQUIRED":
      return t("logicalModelPage.validation.required");
    case "INVALID_NAME":
      return t("logicalModelPage.validation.invalidName");
    case "TOO_LONG":
      return t("logicalModelPage.validation.tooLong");
    case "CONTROL_CHARACTER":
      return t("logicalModelPage.validation.controlCharacter");
    case "INVALID_TARGET":
      return t("logicalModelPage.validation.invalidTarget");
  }
}

function submit(): void {
  const invalid = formElement.value?.querySelector<HTMLElement>(
    '[aria-invalid="true"]',
  );
  if (invalid) {
    invalid.focus();
    return;
  }
  emit("submit");
}

watch(
  () => props.serverError,
  async (error) => {
    if (!error) return;
    await nextTick();
    serverErrorElement.value?.focus();
  },
);
</script>

<template>
  <Drawer
    :open="open"
    :direction="isDesktop ? 'right' : 'bottom'"
    @update:open="(value) => !value && emit('close')"
  >
    <DrawerContent class="flex max-h-[92dvh] flex-col border-gray-200 bg-white p-0 outline-none md:h-full md:max-h-full md:max-w-xl md:rounded-none">
      <form ref="formElement" class="flex min-h-0 flex-1 flex-col" @submit.prevent="submit">
        <DrawerHeader class="border-b border-gray-100 px-4 py-4 text-left sm:px-6">
          <DrawerTitle class="text-lg font-semibold text-gray-900">
            {{ mode === "create" ? $t("logicalModelPage.form.createTitle") : $t("logicalModelPage.form.editTitle") }}
          </DrawerTitle>
          <DrawerDescription class="mt-1 text-sm leading-6 text-gray-500">
            {{ $t("logicalModelPage.form.description") }}
          </DrawerDescription>
        </DrawerHeader>

        <div class="min-h-0 flex-1 space-y-5 overflow-y-auto px-4 py-5 sm:px-6">
          <div class="space-y-1.5">
            <Label for="logical-model-name">
              {{ $t("logicalModelPage.form.name") }}<span class="ml-0.5 text-red-500">*</span>
            </Label>
            <Input
              id="logical-model-name"
              v-model="draft.name"
              :disabled="mode === 'edit'"
              maxlength="128"
              autofocus
              autocomplete="off"
              :aria-invalid="Boolean(errors.name)"
              :aria-describedby="errors.name ? 'logical-model-name-error' : 'logical-model-name-help'"
            />
            <p v-if="errors.name" id="logical-model-name-error" class="text-xs text-red-600">
              {{ validationMessage(errors.name) }}
            </p>
            <p v-else id="logical-model-name-help" class="text-xs leading-5 text-gray-500">
              {{ $t("logicalModelPage.form.nameHelp") }}
            </p>
          </div>

          <div class="space-y-1.5">
            <Label for="logical-model-description">{{ $t("logicalModelPage.form.descriptionLabel") }}</Label>
            <textarea
              id="logical-model-description"
              v-model="draft.description"
              rows="4"
              maxlength="500"
              class="w-full rounded-md border border-gray-200 bg-white px-3 py-2 text-sm outline-none focus:border-gray-400 focus:ring-2 focus:ring-gray-100"
              :aria-invalid="Boolean(errors.description)"
              :aria-describedby="errors.description ? 'logical-model-description-error' : 'logical-model-description-count'"
            />
            <p v-if="errors.description" id="logical-model-description-error" class="text-xs text-red-600">
              {{ validationMessage(errors.description) }}
            </p>
            <p v-else id="logical-model-description-count" class="text-xs text-gray-500">
              {{ descriptionLength }} / 500
            </p>
          </div>

          <div v-if="mode === 'create'" class="space-y-1.5">
            <Label for="logical-model-target">
              {{ $t("logicalModelPage.form.target") }}<span class="ml-0.5 text-red-500">*</span>
            </Label>
            <Select
              :model-value="draft.target_model_id"
              @update:model-value="draft.target_model_id = String($event ?? '')"
            >
              <SelectTrigger
                id="logical-model-target"
                class="w-full"
                :aria-invalid="Boolean(errors.target_model_id)"
              >
                <SelectValue :placeholder="$t('logicalModelPage.form.targetPlaceholder')" />
              </SelectTrigger>
              <SelectContent>
                <SelectItem v-for="model in models" :key="model.id" :value="String(model.id)">
                  {{ targetLabel(model) }}
                </SelectItem>
              </SelectContent>
            </Select>
            <p v-if="errors.target_model_id" class="text-xs text-red-600">
              {{ validationMessage(errors.target_model_id) }}
            </p>
            <p v-else-if="targetError" class="text-xs text-red-600">{{ targetError }}</p>
            <p v-else class="text-xs leading-5 text-gray-500">
              {{ $t("logicalModelPage.form.targetHelp") }}
            </p>
          </div>

          <div v-else-if="detail" class="space-y-3 border-y border-gray-100 py-4">
            <div class="flex items-center justify-between gap-3">
              <p class="text-sm font-medium text-gray-900">{{ $t("logicalModelPage.form.boundTarget") }}</p>
              <Badge variant="outline" class="font-mono text-[11px]">
                {{ $t(`modelKinds.${detail.target.model_kind}`) }}
              </Badge>
            </div>
            <dl class="grid grid-cols-[7rem_minmax(0,1fr)] gap-x-3 gap-y-2 text-sm">
              <dt class="text-gray-500">{{ $t("logicalModelPage.form.physicalModel") }}</dt>
              <dd class="truncate font-mono text-gray-800">{{ detail.target.public_name }} · #{{ detail.target.id }}</dd>
              <dt class="text-gray-500">{{ $t("logicalModelPage.form.provider") }}</dt>
              <dd class="truncate text-gray-800">{{ detail.target.provider.name }} · {{ detail.target.provider.provider_key }}</dd>
              <dt class="text-gray-500">{{ $t("logicalModelPage.table.revision") }}</dt>
              <dd class="font-mono text-gray-800">v{{ detail.logical_model.revision }}</dd>
            </dl>
            <p class="text-xs leading-5 text-gray-500">{{ $t("logicalModelPage.form.targetReadonly") }}</p>
          </div>

          <div
            v-if="targetHasWarning"
            class="flex items-start gap-3 rounded-lg border border-amber-200 bg-amber-50 px-3.5 py-3 text-sm text-amber-900"
          >
            <AlertTriangle class="mt-0.5 h-4 w-4 shrink-0" />
            <p class="leading-5">{{ $t("logicalModelPage.form.inactiveTargetWarning") }}</p>
          </div>

          <div class="flex items-center justify-between gap-4 rounded-lg border border-gray-200 p-3.5">
            <div>
              <Label for="logical-model-enabled" class="text-sm font-medium text-gray-900">
                {{ $t("logicalModelPage.form.enabled") }}
              </Label>
              <p class="mt-1 text-xs leading-5 text-gray-500">{{ $t("logicalModelPage.form.enabledHelp") }}</p>
            </div>
            <Checkbox
              id="logical-model-enabled"
              :model-value="draft.is_enabled"
              @update:model-value="draft.is_enabled = Boolean($event)"
            />
          </div>

          <div
            v-if="serverError"
            ref="serverErrorElement"
            tabindex="-1"
            role="alert"
            class="rounded-lg border border-red-200 bg-red-50 px-3.5 py-3 text-sm leading-5 text-red-700 outline-none"
          >
            {{ serverError }}
          </div>
        </div>

        <DrawerFooter class="border-t border-gray-100 bg-white px-4 py-3 sm:flex-row sm:justify-end sm:px-6">
          <Button type="button" variant="ghost" class="text-gray-600" :disabled="saving" @click="emit('close')">
            {{ $t("common.cancel") }}
          </Button>
          <Button type="submit" :disabled="saving || (mode === 'create' && models.length === 0)">
            <Loader2 v-if="saving" class="mr-1.5 h-4 w-4 animate-spin" />
            <Save v-else class="mr-1.5 h-4 w-4" />
            {{ saving ? $t("logicalModelPage.form.saving") : $t("common.save") }}
          </Button>
        </DrawerFooter>
      </form>
    </DrawerContent>
  </Drawer>
</template>
