<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { computed, nextTick, ref, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { AlertTriangle, Check, ChevronsUpDown, Loader2, Save, X } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Combobox, ComboboxAnchor, ComboboxEmpty, ComboboxGroup, ComboboxInput,
  ComboboxItem, ComboboxItemIndicator, ComboboxList, ComboboxTrigger, ComboboxViewport,
} from "@/components/ui/combobox";
import { Switch } from "@/components/ui/switch";
import {
  Drawer,
  DrawerContent,
  DrawerDescription,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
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
import {
  MODEL_CAPABILITIES,
  effectiveLogicalCapabilities,
  setModelCapability,
} from "@/pages/model-edit/composables/modelCapabilities";
import type { ModelCapability } from "@/services/types";
import { buildLogicalTargetGroups } from "../composables/logicalModelViewModel";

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
const targetOpen = ref(false);
const targetSearch = ref("");
const targetGroups = computed(() => buildLogicalTargetGroups(props.models, targetSearch.value));

const selectedModel = computed(() =>
  props.models.find((model) => String(model.id) === draft.value.target_model_id),
);
const selectedProvider = computed(() => {
  const providerId = selectedModel.value?.provider_id;
  return props.providers.find((provider) => provider.id === providerId);
});
const targetHasWarning = computed(() => {
  return Boolean(
    selectedModel.value &&
      (!selectedModel.value.is_enabled || selectedProvider.value?.is_enabled === false),
  );
});
const descriptionLength = computed(() => Array.from(draft.value.description).length);
const effectiveCapabilities = computed(() =>
  effectiveLogicalCapabilities(
    selectedModel.value?.capabilities ?? [],
    draft.value.policy_mode,
    draft.value.allowed_capabilities,
  ),
);

function targetLabel(model: ModelSummaryItem): string {
  return `${model.provider_name} · ${model.public_name}`;
}

watch(() => props.open, () => {
  targetOpen.value = false;
  targetSearch.value = "";
});

function toggleCapability(
  capability: ModelCapability,
  value: boolean | "indeterminate",
): void {
  draft.value.allowed_capabilities = setModelCapability(
    draft.value.allowed_capabilities,
    capability,
    value === true,
  );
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
    :handle-only="true"
    @update:open="(value) => !value && emit('close')"
  >
    <DrawerContent
      data-vaul-no-drag
      class="select-text! flex max-h-[92dvh] flex-col border-gray-200 bg-white p-0 outline-none md:h-full md:max-h-full md:max-w-xl md:rounded-none"
    >
      <form ref="formElement" class="flex min-h-0 flex-1 flex-col" @submit.prevent="submit">
        <DrawerHeader class="flex flex-row items-start justify-between gap-3 border-b border-gray-200/80 px-4 py-4 text-left sm:px-6">
          <div class="min-w-0">
            <DrawerTitle class="text-base font-semibold text-gray-900">
              {{ mode === "create" ? $t("logicalModelPage.form.createTitle") : $t("logicalModelPage.form.editTitle") }}
            </DrawerTitle>
            <DrawerDescription class="mt-0.5 text-xs leading-5 text-gray-500">
              {{ $t("logicalModelPage.form.description") }}
            </DrawerDescription>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            class="h-8 w-8 shrink-0 text-gray-500 hover:text-gray-900"
            :aria-label="$t('common.close')"
            @click="emit('close')"
          >
            <X class="h-4 w-4" />
          </Button>
        </DrawerHeader>

        <div class="min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-5 sm:px-6">
          <div class="space-y-4 rounded-xl border border-gray-200/80 bg-white p-4">
            <div class="space-y-1.5">
              <div class="flex items-center gap-1.5">
                <Label for="logical-model-name">
                  {{ $t("logicalModelPage.form.name") }}<span class="ml-0.5 text-red-500">*</span>
                </Label>
                <HelpHint v-if="!errors.name" :label="$t('common.details')" :content="$t('logicalModelPage.form.nameHelp')" />
              </div>
              <Input
                id="logical-model-name"
                v-model="draft.name"
                class="font-mono text-sm"
                maxlength="128"
                autofocus
                autocomplete="off"
                :aria-invalid="Boolean(errors.name)"
                :aria-describedby="errors.name ? 'logical-model-name-error' : 'logical-model-name-help'"
              />
              <p v-if="errors.name" id="logical-model-name-error" class="text-xs text-red-600">
                {{ validationMessage(errors.name) }}
              </p>
            </div>

            <div class="space-y-1.5">
              <Label for="logical-model-description">{{ $t("logicalModelPage.form.descriptionLabel") }}</Label>
              <Textarea
                id="logical-model-description"
                v-model="draft.description"
                maxlength="500"
                class="min-h-20"
                :aria-invalid="Boolean(errors.description)"
                :aria-describedby="errors.description ? 'logical-model-description-error' : 'logical-model-description-count'"
              />
              <p v-if="errors.description" id="logical-model-description-error" class="text-xs text-red-600">
                {{ validationMessage(errors.description) }}
              </p>
              <p v-else id="logical-model-description-count" class="text-xs tabular-nums text-gray-500">
                {{ descriptionLength }} / 500
              </p>
            </div>
          </div>

          <div class="space-y-2 rounded-xl border border-gray-200/80 bg-white p-4">
            <div class="flex items-center gap-1.5">
              <Label for="logical-model-target">
                {{ $t("logicalModelPage.form.target") }}<span class="ml-0.5 text-red-500">*</span>
              </Label>
              <HelpHint v-if="!errors.target_model_id && !targetError" :label="$t('common.details')" :content="$t('logicalModelPage.form.targetHelp')" />
            </div>
            <Combobox
              v-model:open="targetOpen"
              :model-value="draft.target_model_id"
              ignore-filter
              @update:model-value="draft.target_model_id = String($event ?? '')"
            >
              <ComboboxAnchor as-child>
                <ComboboxTrigger as-child>
                  <Button id="logical-model-target" type="button" variant="outline" class="w-full min-w-0 justify-between font-normal" :aria-invalid="Boolean(errors.target_model_id)">
                    <span class="truncate">{{ selectedModel ? targetLabel(selectedModel) : $t('logicalModelPage.form.targetPlaceholder') }}</span>
                    <ChevronsUpDown class="text-muted-foreground" aria-hidden="true" />
                  </Button>
                </ComboboxTrigger>
              </ComboboxAnchor>
              <ComboboxList align="start" :collision-padding="12" class="w-(--reka-combobox-trigger-width) max-w-[calc(100vw-2rem)]" data-logical-target-list>
                <ComboboxInput v-model="targetSearch" :display-value="() => ''" :placeholder="$t('logicalModelPage.form.searchTargets')" :aria-label="$t('logicalModelPage.form.searchTargets')" />
                <ComboboxViewport class="min-h-0 max-h-64 flex-1 overflow-x-hidden overflow-y-auto overscroll-contain">
                  <ComboboxEmpty class="py-6 text-center text-sm text-muted-foreground">{{ $t('logicalModelPage.form.noMatchingTargets') }}</ComboboxEmpty>
                  <ComboboxGroup v-for="group in targetGroups" :key="group.providerId" :heading="group.providerName" :data-logical-target-provider="group.providerId">
                    <ComboboxItem v-for="model in group.models" :key="model.id" :value="String(model.id)" :data-logical-target-model="model.id" class="whitespace-normal">
                      <span class="min-w-0 break-words">{{ model.public_name }}</span>
                      <ComboboxItemIndicator class="ml-auto"><Check aria-hidden="true" /></ComboboxItemIndicator>
                    </ComboboxItem>
                  </ComboboxGroup>
                </ComboboxViewport>
              </ComboboxList>
            </Combobox>
            <p v-if="errors.target_model_id" class="text-xs text-red-600">
              {{ validationMessage(errors.target_model_id) }}
            </p>
            <p v-else-if="targetError" class="text-xs text-red-600">{{ targetError }}</p>

            <div
              v-if="targetHasWarning"
              class="mt-2 flex items-start gap-2.5 rounded-lg border border-amber-200 bg-amber-50/80 px-3 py-2.5 text-xs text-amber-900"
            >
              <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <p class="leading-5">{{ $t("logicalModelPage.form.inactiveTargetWarning") }}</p>
            </div>
          </div>

          <fieldset class="space-y-3 rounded-xl border border-gray-200/80 bg-white p-4">
            <legend class="text-sm font-semibold text-gray-900">{{ $t("logicalModelPage.policy.label") }}</legend>
            <Select v-model="draft.policy_mode">
              <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="FOLLOW_TARGET">{{ $t("logicalModelPage.policy.FOLLOW_TARGET") }}</SelectItem>
                <SelectItem value="ALLOW_ONLY">{{ $t("logicalModelPage.policy.ALLOW_ONLY") }}</SelectItem>
              </SelectContent>
            </Select>
            <p class="text-xs leading-5 text-gray-500">{{ $t(`logicalModelPage.policy.help.${draft.policy_mode}`) }}</p>
            <div v-if="draft.policy_mode === 'ALLOW_ONLY'" class="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <label
                v-for="capability in MODEL_CAPABILITIES"
                :key="capability"
                class="flex cursor-pointer items-start gap-3 rounded-lg border p-3 transition-colors"
                :class="draft.allowed_capabilities.includes(capability) ? 'border-gray-900/25 bg-gray-50/90' : 'border-gray-200/80 bg-white hover:border-gray-300'"
              >
                <Checkbox
                  class="mt-0.5"
                  :model-value="draft.allowed_capabilities.includes(capability)"
                  @update:model-value="toggleCapability(capability, $event)"
                />
                <span class="text-sm text-gray-800">{{ $t(`modelCapabilities.items.${capability}.label`) }}</span>
              </label>
            </div>
            <div class="rounded-lg border border-gray-100 bg-gray-50/60 px-3 py-2.5">
              <p class="text-[11px] font-medium text-gray-600">{{ $t("logicalModelPage.policy.effective") }}</p>
              <div class="mt-2 flex flex-wrap gap-1.5">
                <Badge v-for="capability in effectiveCapabilities" :key="capability" variant="secondary" class="bg-white text-[11px] font-normal text-gray-700 border border-gray-200/80">
                  {{ $t(`modelCapabilities.items.${capability}.label`) }}
                </Badge>
                <span v-if="effectiveCapabilities.length === 0" class="text-xs text-gray-500">{{ $t("logicalModelPage.policy.empty") }}</span>
              </div>
            </div>
          </fieldset>

          <div class="flex items-center justify-between gap-4 rounded-xl border border-gray-200/80 bg-gray-50/50 px-4 py-3">
            <div class="flex items-center gap-1.5">
              <Label for="logical-model-enabled" class="cursor-pointer text-sm font-medium text-gray-900">
                {{ $t("logicalModelPage.form.enabled") }}
              </Label>
              <HelpHint :label="$t('common.details')" :content="$t('logicalModelPage.form.enabledHelp')" />
            </div>
            <Switch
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

        <DrawerFooter class="border-t border-gray-200/80 bg-white px-4 py-3.5 sm:flex-row sm:justify-end sm:px-6">
          <Button type="button" variant="outline" :disabled="saving" @click="emit('close')">
            {{ $t("common.cancel") }}
          </Button>
          <Button type="submit" :disabled="saving || models.length === 0">
            <Loader2 v-if="saving" class="mr-1.5 h-4 w-4 animate-spin" />
            <Save v-else class="mr-1.5 h-4 w-4" />
            {{ saving ? $t("logicalModelPage.form.saving") : $t("common.save") }}
          </Button>
        </DrawerFooter>
      </form>
    </DrawerContent>
  </Drawer>
</template>
