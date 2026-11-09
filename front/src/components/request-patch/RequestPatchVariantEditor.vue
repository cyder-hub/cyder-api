<template>
  <Drawer :open="props.open" @update:open="(open) => emit('update:open', open)">
    <DrawerContent
      :class="[
        'flex max-h-[94dvh] flex-col border-gray-200 bg-white p-0 outline-none',
        'md:h-full md:max-h-full md:max-w-2xl md:rounded-none',
      ]"
    >
      <DrawerHeader class="border-b border-gray-100 px-4 py-4 text-left sm:px-6">
        <DrawerTitle class="text-lg font-semibold text-gray-900">
          {{ props.variant ? t("requestPatchVariant.editor.editTitle") : t("requestPatchVariant.editor.addTitle") }}
        </DrawerTitle>
      </DrawerHeader>

      <div class="min-h-0 flex-1 space-y-5 overflow-y-auto px-4 py-5 sm:px-6">
        <div class="rounded-lg border border-gray-200 bg-gray-50 px-3.5 py-3">
          <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">
            {{ t("requestPatchVariant.fields.requestContract") }}
          </p>
          <p class="mt-1 break-all font-mono text-sm text-gray-900">
            {{ t(`requestPatchVariant.contracts.${props.requestContract}`) }}
          </p>
        </div>
        <div class="grid gap-4 sm:grid-cols-2">
          <div class="space-y-1.5 sm:col-span-2">
            <Label class="text-gray-700">{{ t("requestPatchVariant.fields.suffix") }}</Label>
            <Input
              v-model="suffixText"
              :placeholder="t('requestPatchVariant.editor.suffixPlaceholder')"
              class="font-mono text-sm"
            />
          </div>

          <div class="flex items-center justify-between py-2">
            <div>
              <Label class="text-gray-700">{{ t("requestPatchVariant.fields.enabled") }}</Label>
            </div>
            <Switch v-model="draft.enabled" />
          </div>

          <div class="flex items-center justify-between py-2">
            <div>
              <Label class="text-gray-700">{{ t("requestPatchVariant.fields.expose") }}</Label>
            </div>
            <Switch v-model="draft.expose_in_models" :disabled="!draft.enabled" />
          </div>
        </div>

        <section class="space-y-3">
          <div class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
            <h3 class="text-sm font-semibold text-gray-900">{{ t("requestPatchVariant.fields.rules") }}</h3>
            <Button
              variant="outline"
              size="sm"
              class="w-full sm:w-auto"
              @click="openRuleEditor()"
            >
              <Plus class="mr-1.5 h-4 w-4" />
              {{ t("requestPatchVariant.actions.addRule") }}
            </Button>
          </div>

          <div
            v-if="draft.rules.length === 0"
            class="rounded-lg border border-dashed border-gray-200 bg-gray-50/60 px-4 py-7 text-sm text-gray-500"
          >
            {{ t("requestPatchVariant.emptyRules") }}
          </div>

          <div v-else class="divide-y divide-gray-100 rounded-lg border border-gray-200">
            <div v-for="(rule, index) in draft.rules" :key="`${rule.target}-${index}`" class="space-y-3 px-3 py-3.5 sm:px-4">
              <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
                <div class="min-w-0 flex-1 space-y-2">
                  <div class="flex flex-wrap items-center gap-1.5">
                    <Badge variant="outline" class="font-mono text-[10px]">
                      {{ t(`requestPatchVariant.placements.${rule.placement}`) }}
                    </Badge>
                    <Badge variant="secondary" class="font-mono text-[10px]">
                      {{ t(`requestPatchVariant.operations.${rule.operation}`) }}
                    </Badge>
                  </div>
                  <p class="break-all font-mono text-sm text-gray-900">{{ rule.target }}</p>
                  <p class="break-all font-mono text-xs text-gray-500">
                    {{ formatRequestPatchValueForDisplayFromText(rule.value_json_text, rule.operation) }}
                  </p>
                  <p v-if="rule.description" class="text-xs leading-5 text-gray-500">{{ rule.description }}</p>
                </div>
                <div class="flex shrink-0 items-center gap-1 sm:justify-end">
                  <Button variant="ghost" size="icon-sm" class="text-gray-600" :aria-label="t('requestPatchVariant.actions.editRule')" @click="openRuleEditor(index)">
                    <Pencil class="h-4 w-4" />
                  </Button>
                  <Button variant="ghost" size="icon-sm" class="text-gray-400 hover:text-red-600" :aria-label="t('requestPatchVariant.actions.deleteRule')" @click="removeRule(index)">
                    <Trash2 class="h-4 w-4" />
                  </Button>
                </div>
              </div>
            </div>
          </div>
        </section>

        <p v-if="formError" class="rounded-md border border-red-200 bg-red-50 px-3 py-2 text-sm leading-5 text-red-700">
          {{ formError }}
        </p>
      </div>

      <DrawerFooter class="border-t border-gray-100 px-4 py-4 sm:flex-row sm:justify-end sm:px-6">
        <Button variant="ghost" class="w-full text-gray-600 sm:w-auto" :disabled="isBusy" @click="emit('update:open', false)">
          {{ t("common.cancel") }}
        </Button>
        <Button class="w-full sm:w-auto" :disabled="isBusy" @click="handleSave">
          <Loader2 v-if="isSaving" class="mr-1.5 h-4 w-4 animate-spin" />
          {{ t("common.save") }}
        </Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>

  <Drawer :open="isRuleEditorOpen" :direction="isDesktop ? 'right' : 'bottom'" @update:open="(open) => (isRuleEditorOpen = open)">
    <DrawerContent class="flex max-h-[94dvh] flex-col border-gray-200 bg-white p-0 outline-none md:h-full md:max-h-full md:max-w-xl md:rounded-none">
      <DrawerHeader class="border-b border-gray-100 px-4 py-4 text-left sm:px-6">
        <DrawerTitle class="text-lg font-semibold text-gray-900">
          {{ activeRuleIndex === null ? t("requestPatchVariant.editor.addRuleTitle") : t("requestPatchVariant.editor.editRuleTitle") }}
        </DrawerTitle>
        <DrawerDescription class="mt-1 text-sm text-gray-500">
          {{ t("requestPatchVariant.editor.ruleDescription") }}
        </DrawerDescription>
      </DrawerHeader>

      <div class="min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-5 sm:px-6">
        <div class="grid gap-4 sm:grid-cols-2">
          <div class="space-y-1.5">
            <Label class="text-gray-700">{{ t("requestPatchVariant.fields.placement") }}</Label>
            <Select v-model="ruleForm.placement">
              <SelectTrigger class="w-full"><SelectValue :placeholder="t('requestPatchVariant.editor.selectPlacement')" /></SelectTrigger>
              <SelectContent>
                <SelectGroup>
                <SelectItem v-for="placement in placementOptions" :key="placement" :value="placement">
                  {{ t(`requestPatchVariant.placements.${placement}`) }}
                </SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>
          </div>
          <div class="space-y-1.5">
            <Label class="text-gray-700">{{ t("requestPatchVariant.fields.operation") }}</Label>
            <Select v-model="ruleForm.operation">
              <SelectTrigger class="w-full"><SelectValue :placeholder="t('requestPatchVariant.editor.selectOperation')" /></SelectTrigger>
              <SelectContent>
                <SelectGroup>
                <SelectItem v-for="operation in operationOptions" :key="operation" :value="operation">
                  {{ t(`requestPatchVariant.operations.${operation}`) }}
                </SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>
          </div>
        </div>

        <div class="space-y-1.5">
          <Label class="text-gray-700">{{ t("requestPatchVariant.fields.target") }}</Label>
          <Input v-model="ruleForm.target" :placeholder="targetPlaceholder" class="font-mono text-sm" />
          <p class="text-xs leading-5 text-gray-500">{{ targetHelp }}</p>
          <HelpHint v-if="requestContract === 'IMAGES_EDITS' && ruleForm.placement === 'BODY'" :label="t('common.details')" :content="t('requestPatchVariant.editor.multipartBodyHelp')" />
        </div>

        <div class="space-y-1.5">
          <Label class="text-gray-700">
            {{ t("requestPatchVariant.fields.value") }}
            <span v-if="ruleForm.operation === 'SET'" class="ml-0.5 text-red-500">*</span>
          </Label>
          <Textarea
            v-model="ruleForm.value_json_text"
            :disabled="ruleForm.operation === 'REMOVE'"
            :placeholder="ruleForm.operation === 'REMOVE' ? t('requestPatchVariant.editor.removeValuePlaceholder') : t('requestPatchVariant.editor.valuePlaceholder')"
            class="min-h-32 font-mono text-sm"
          />
          <p class="text-xs leading-5 text-gray-500">{{ t("requestPatchVariant.editor.valueHelp") }}</p>
        </div>

        <div class="space-y-1.5">
          <Label class="text-gray-700">{{ t("requestPatchVariant.fields.description") }}</Label>
          <Textarea v-model="ruleForm.description" :placeholder="t('requestPatchVariant.editor.descriptionPlaceholder')" class="min-h-24" />
        </div>

        <p v-if="ruleError" class="rounded-md border border-red-200 bg-red-50 px-3 py-2 text-sm leading-5 text-red-700">{{ ruleError }}</p>
      </div>

      <DrawerFooter class="border-t border-gray-100 px-4 py-4 sm:flex-row sm:justify-end sm:px-6">
        <Button variant="ghost" class="w-full text-gray-600 sm:w-auto" @click="isRuleEditorOpen = false">{{ t("common.cancel") }}</Button>
        <Button class="w-full sm:w-auto" @click="saveRuleDraft">{{ t("common.save") }}</Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>

</template>

<script setup lang="ts">
import { computed, onScopeDispose, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useMediaQuery } from "@vueuse/core";
import { Loader2, Pencil, Plus, Trash2 } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Drawer,
  DrawerContent,
  DrawerDescription,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import HelpHint from "@/components/HelpHint.vue";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { normalizeMutationError } from "@/composables/mutationErrors";
import {
  buildRequestPatchRuleInput,
  buildRequestPatchVariantPayload,
  formatRequestPatchValueForDisplay,
  type RequestPatchRuleEditorState,
  type RequestPatchVariantEditorState,
  variantEditorStateFromAggregate,
} from "@/utils/requestPatch";
import type {
  ApiRequestContractId,
  RequestPatchOperation,
  RequestPatchPlacement,
  RequestPatchVariantAggregate,
  RequestPatchVariantInput,
} from "@/services/types";

const props = defineProps<{
  open: boolean;
  providerId: number;
  requestContract: ApiRequestContractId;
  modelId?: number | null;
  initialSuffix?: string | null;
  variant: RequestPatchVariantAggregate | null;
  requireSuffix?: boolean;
  canInheritRules?: boolean;
  onSave: (payload: RequestPatchVariantInput) => Promise<boolean>;
}>();

const emit = defineEmits<{
  "update:open": [value: boolean];
}>();

const { t } = useI18n();
const isDesktop = useMediaQuery("(min-width: 768px)");
const draft = ref<RequestPatchVariantEditorState>(createEmptyVariant());
const ruleForm = ref<RequestPatchRuleEditorState>(createEmptyRule());
const activeRuleIndex = ref<number | null>(null);
const isRuleEditorOpen = ref(false);
const isSaving = ref(false);
let editorGeneration = 0;
onScopeDispose(() => { ++editorGeneration; });
const formError = ref<string | null>(null);
const ruleError = ref<string | null>(null);

const suffixText = computed({
  get: () => draft.value.suffix ?? "",
  set: (value: string) => {
    draft.value.suffix = value.trim() || null;
  },
});

function createEmptyRule(): RequestPatchRuleEditorState {
  return {
    placement: "HEADER",
    target: "",
    operation: "SET",
    value_json_text: "",
    description: "",
  };
}

function createEmptyVariant(): RequestPatchVariantEditorState {
  return {
    provider_id: props.providerId,
    request_contract: props.requestContract,
    model_id: props.modelId ?? null,
    suffix: props.initialSuffix ?? null,
    enabled: true,
    expose_in_models: false,
    rules: [],
  };
}

function resetDraft() {
  draft.value = props.variant
    ? variantEditorStateFromAggregate(props.variant)
    : createEmptyVariant();
  formError.value = null;
  ruleError.value = null;
}

watch(
  () => [props.open, props.variant?.variant.id, props.providerId, props.requestContract, props.modelId, props.initialSuffix],
  ([open]) => {
    ++editorGeneration;
    isSaving.value = false;
    if (open) resetDraft();
  },
  { immediate: true },
);

watch(() => draft.value.enabled, enabled => { if (!enabled) draft.value.expose_in_models = false; });

const placementOptions: RequestPatchPlacement[] = ["HEADER", "QUERY", "BODY"];
const operationOptions: RequestPatchOperation[] = ["SET", "REMOVE"];

const isBusy = computed(() => isSaving.value);
const targetPlaceholder = computed(() => {
  switch (ruleForm.value.placement) {
    case "QUERY":
      return t("requestPatchVariant.editor.targetPlaceholderQuery");
    case "BODY":
      return t("requestPatchVariant.editor.targetPlaceholderBody");
    default:
      return t("requestPatchVariant.editor.targetPlaceholderHeader");
  }
});
const targetHelp = computed(() => t(`requestPatchVariant.editor.targetHelp${ruleForm.value.placement}`));

function formatRequestPatchValueForDisplayFromText(value: string, operation: RequestPatchOperation) {
  if (operation === "REMOVE") return t("requestPatchVariant.editor.removeValuePlaceholder");
  try {
    return formatRequestPatchValueForDisplay(JSON.stringify(JSON.parse(value)));
  } catch {
    return value || t("requestPatchVariant.editor.valuePlaceholder");
  }
}

function openRuleEditor(index?: number) {
  activeRuleIndex.value = index ?? null;
  ruleForm.value = index === undefined ? createEmptyRule() : { ...draft.value.rules[index] };
  ruleError.value = null;
  isRuleEditorOpen.value = true;
}

function saveRuleDraft() {
  const result = buildRequestPatchRuleInput(ruleForm.value);
  if (result.error) {
    ruleError.value = t(`requestPatchVariant.errors.${result.error}`);
    return;
  }
  if (activeRuleIndex.value === null) {
    draft.value.rules.push({ ...ruleForm.value, target: ruleForm.value.target.trim() });
  } else {
    draft.value.rules[activeRuleIndex.value] = { ...ruleForm.value, target: ruleForm.value.target.trim() };
  }
  isRuleEditorOpen.value = false;
}

function removeRule(index: number) {
  draft.value.rules.splice(index, 1);
}

function buildPayload(): { payload: RequestPatchVariantInput | null; error: string | null } {
  const state = {
    ...draft.value,
    provider_id: props.providerId,
    request_contract: props.requestContract,
    model_id: props.modelId ?? null,
    suffix: draft.value.suffix?.trim() || null,
  };
  if (props.requireSuffix && state.suffix === null) {
    return { payload: null, error: "suffixRequired" };
  }
  return buildRequestPatchVariantPayload(state, props.canInheritRules);
}

async function handleSave() {
  if (isSaving.value) return;
  const result = buildPayload();
  if (result.error || !result.payload) {
    formError.value = t(`requestPatchVariant.errors.${result.error ?? "invalid"}`);
    return;
  }
  await commit(result.payload);
}

async function commit(payload: RequestPatchVariantInput) {
  const generation = editorGeneration;
  isSaving.value = true;
  formError.value = null;
  try {
    const saved = await props.onSave(payload);
    if (saved && generation === editorGeneration && props.open) {
      emit("update:open", false);
    }
  } catch (error: unknown) {
    if (generation === editorGeneration) formError.value = normalizeMutationError(error, t("common.unknownError")).message;
  } finally {
    if (generation === editorGeneration) isSaving.value = false;
  }
}
</script>
