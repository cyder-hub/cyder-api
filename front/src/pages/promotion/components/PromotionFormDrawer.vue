<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { Loader2, Save } from "lucide-vue-next";

import { Button } from "@/components/ui/button";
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
import type {
  ModelSummaryItem,
  ProviderSummaryItem,
  PromotionScope,
} from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import type {
  PromotionFormDraft,
  PromotionFormErrors,
  PromotionFormMode,
} from "../composables/promotionForm";
import { parseUtcInput } from "../composables/promotionForm";

const props = defineProps<{
  open: boolean;
  mode: PromotionFormMode;
  saving: boolean;
  serverError: string | null;
  errors: PromotionFormErrors;
  providers: ProviderSummaryItem[];
  models: ModelSummaryItem[];
}>();
const draft = defineModel<PromotionFormDraft>("draft", { required: true });
const emit = defineEmits<{ close: []; submit: [] }>();

const isDesktop = useMediaQuery("(min-width: 768px)");
const formElement = ref<HTMLFormElement | null>(null);
const serverErrorElement = ref<HTMLElement | null>(null);
const selectableTargets = computed(() =>
  draft.value.scope === "PROVIDER" ? props.providers : props.models,
);

function targetId(option: ProviderSummaryItem | ModelSummaryItem): string {
  return String(option.id);
}

function targetLabel(option: ProviderSummaryItem | ModelSummaryItem): string {
  if ("model_name" in option) {
    return `${option.model_name} · ${option.provider_name} · #${option.id}`;
  }
  return `${option.name} · ${option.provider_key} · #${option.id}`;
}

function changeScope(scope: unknown): void {
  if (props.mode === "edit") return;
  draft.value.scope = scope as PromotionScope;
  draft.value.target_id = "";
}

function localHelper(raw: string): string {
  const timestamp = parseUtcInput(raw);
  return timestamp === null ? "" : formatTimestamp(timestamp);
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
            {{ mode === "create" ? $t("promotionPage.form.createTitle") : $t("promotionPage.form.editTitle") }}
          </DrawerTitle>
          <DrawerDescription class="mt-1 text-sm leading-6 text-gray-500">
            {{ $t("promotionPage.form.description") }}
          </DrawerDescription>
        </DrawerHeader>

        <div class="min-h-0 flex-1 space-y-5 overflow-y-auto px-4 py-5 sm:px-6">
          <div class="space-y-1.5">
            <Label for="promotion-name">{{ $t("promotionPage.form.name") }}</Label>
            <Input
              id="promotion-name"
              v-model="draft.name"
              maxlength="120"
              autofocus
              :aria-invalid="Boolean(errors.name)"
              :aria-describedby="errors.name ? 'promotion-name-error' : undefined"
            />
            <p v-if="errors.name" id="promotion-name-error" class="text-xs text-red-600">
              {{ $t(`promotionPage.validation.${errors.name}`) }}
            </p>
          </div>

          <div class="space-y-1.5">
            <Label for="promotion-description">{{ $t("promotionPage.form.descriptionLabel") }}</Label>
            <textarea
              id="promotion-description"
              v-model="draft.description"
              rows="3"
              maxlength="1000"
              class="w-full rounded-md border border-gray-200 bg-white px-3 py-2 text-sm outline-none focus:border-gray-400 focus:ring-2 focus:ring-gray-100"
              :aria-invalid="Boolean(errors.description)"
              :aria-describedby="errors.description ? 'promotion-description-error' : 'promotion-description-count'"
            />
            <p v-if="errors.description" id="promotion-description-error" class="text-xs text-red-600">
              {{ $t(`promotionPage.validation.${errors.description}`) }}
            </p>
            <p id="promotion-description-count" class="text-xs text-gray-500">
              {{ draft.description.length }} / 1000
            </p>
          </div>

          <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div class="space-y-1.5">
              <Label for="promotion-scope">{{ $t("promotionPage.scope") }}</Label>
              <Select :model-value="draft.scope" :disabled="mode === 'edit'" @update:model-value="changeScope">
                <SelectTrigger id="promotion-scope" class="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="PROVIDER">{{ $t("promotion.scope.PROVIDER") }}</SelectItem>
                  <SelectItem value="MODEL">{{ $t("promotion.scope.MODEL") }}</SelectItem>
                </SelectContent>
              </Select>
            </div>
            <div class="space-y-1.5">
              <Label for="promotion-target">{{ $t("promotionPage.form.target") }}</Label>
              <Select v-model="draft.target_id" :disabled="mode === 'edit'">
                <SelectTrigger
                  id="promotion-target"
                  class="w-full"
                  :aria-invalid="Boolean(errors.target_id)"
                  :aria-describedby="errors.target_id ? 'promotion-target-error' : undefined"
                >
                  <SelectValue :placeholder="$t('promotionPage.form.targetPlaceholder')" />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem
                    v-for="target in selectableTargets"
                    :key="targetId(target)"
                    :value="targetId(target)"
                  >
                    {{ targetLabel(target) }}
                  </SelectItem>
                </SelectContent>
              </Select>
              <p v-if="errors.target_id" id="promotion-target-error" class="text-xs text-red-600">
                {{ $t(`promotionPage.validation.${errors.target_id}`) }}
              </p>
              <p v-if="mode === 'edit'" class="text-xs leading-5 text-gray-500">
                {{ $t("promotionPage.form.immutableTarget") }}
              </p>
            </div>
          </div>

          <div class="space-y-1.5">
            <Label for="promotion-discount">{{ $t("promotionPage.form.discount") }}</Label>
            <div class="relative">
              <Input
                id="promotion-discount"
                v-model="draft.discount_percent"
                inputmode="decimal"
                class="pr-10 font-mono"
                :aria-invalid="Boolean(errors.discount_percent)"
                :aria-describedby="errors.discount_percent ? 'promotion-discount-error' : 'promotion-discount-help'"
              />
              <span class="pointer-events-none absolute inset-y-0 right-3 flex items-center text-sm text-gray-500">%</span>
            </div>
            <p v-if="errors.discount_percent" id="promotion-discount-error" class="text-xs text-red-600">
              {{ $t(`promotionPage.validation.${errors.discount_percent}`) }}
            </p>
            <p v-else id="promotion-discount-help" class="text-xs leading-5 text-gray-500">
              {{ $t("promotionPage.form.discountHelp") }}
            </p>
          </div>

          <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div class="space-y-1.5">
              <Label for="promotion-starts-at">{{ $t("promotionPage.form.startsAt") }}</Label>
              <Input
                id="promotion-starts-at"
                v-model="draft.starts_at_utc"
                type="datetime-local"
                step="1"
                :aria-invalid="Boolean(errors.starts_at)"
                :aria-describedby="errors.starts_at ? 'promotion-starts-at-error' : undefined"
              />
              <p v-if="errors.starts_at" id="promotion-starts-at-error" class="text-xs text-red-600">
                {{ $t(`promotionPage.validation.${errors.starts_at}`) }}
              </p>
              <p v-else class="text-xs leading-5 text-gray-500">
                {{ draft.starts_at_utc ? $t("promotionPage.form.localHelper", { value: localHelper(draft.starts_at_utc) }) : $t("promotionPage.form.serverNow") }}
              </p>
            </div>
            <div class="space-y-1.5">
              <Label for="promotion-ends-at">{{ $t("promotionPage.form.endsAt") }}</Label>
              <Input
                id="promotion-ends-at"
                v-model="draft.ends_at_utc"
                type="datetime-local"
                step="1"
                :aria-invalid="Boolean(errors.ends_at)"
                :aria-describedby="errors.ends_at ? 'promotion-ends-at-error' : undefined"
              />
              <p v-if="errors.ends_at" id="promotion-ends-at-error" class="text-xs text-red-600">
                {{ $t(`promotionPage.validation.${errors.ends_at}`) }}
              </p>
              <p v-else class="text-xs leading-5 text-gray-500">
                {{ draft.ends_at_utc ? $t("promotionPage.form.localHelper", { value: localHelper(draft.ends_at_utc) }) : $t("promotionPage.openEnded") }}
              </p>
            </div>
          </div>

          <div ref="serverErrorElement" v-if="serverError" role="alert" tabindex="-1" class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700">
            {{ serverError }}
          </div>
        </div>

        <DrawerFooter class="border-t border-gray-100 px-4 py-4 sm:flex-row sm:justify-end sm:px-6">
          <Button type="button" variant="ghost" class="w-full sm:w-auto" :disabled="saving" @click="emit('close')">
            {{ $t("common.cancel") }}
          </Button>
          <Button type="submit" class="w-full sm:w-auto" :disabled="saving">
            <Loader2 v-if="saving" class="h-4 w-4 animate-spin" />
            <Save v-else class="h-4 w-4" />
            {{ saving ? $t("common.saving") : $t("common.save") }}
          </Button>
        </DrawerFooter>
      </form>
    </DrawerContent>
  </Drawer>
</template>
