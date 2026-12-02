<script setup lang="ts">
import { computed, reactive, ref, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { useI18n } from "vue-i18n";
import { Loader2, X } from "lucide-vue-next";

import { Button } from "@/components/ui/button";
import {
  Drawer,
  DrawerContent,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { createPricingAdjustment } from "@/services/pricingAdjustments";
import { toastController } from "@/services/uiFeedback";
import { parseFactorPermille } from "@/pages/rate-card/composables/rateCardNumbers";

const props = defineProps<{
  open: boolean;
  modelId: number;
  modelName: string;
  providerName?: string | null;
}>();

const emit = defineEmits<{
  "update:open": [value: boolean];
  created: [];
}>();

const { t } = useI18n();
const isDesktop = useMediaQuery("(min-width: 768px)");
const saving = ref(false);
const error = ref<string | null>(null);
const browserTimezone = Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
const form = reactive({ name: "", description: "", factor: "1", startsAt: "", endsAt: "" });
const isOpen = computed({
  get: () => props.open,
  set: (value) => emit("update:open", value),
});

function localInput(timestamp: number): string {
  const date = new Date(timestamp - new Date(timestamp).getTimezoneOffset() * 60_000);
  return date.toISOString().slice(0, 16);
}

function reset(): void {
  const start = Date.now() + 5 * 60_000;
  const stamp = new Intl.DateTimeFormat(undefined, {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  }).format(start);
  form.name = `${props.modelName} · ${stamp}`;
  form.description = "";
  form.factor = "1";
  form.startsAt = localInput(start);
  form.endsAt = localInput(start + 24 * 60 * 60_000);
  error.value = null;
}

const timePreview = computed(() => {
  const starts = Date.parse(form.startsAt);
  const ends = Date.parse(form.endsAt);
  if (!Number.isFinite(starts) || !Number.isFinite(ends)) return null;
  return {
    local: `${new Date(starts).toLocaleString()} → ${new Date(ends).toLocaleString()}`,
    utc: `${new Date(starts).toISOString()} → ${new Date(ends).toISOString()}`,
  };
});

async function submit(): Promise<void> {
  if (saving.value) return;
  error.value = null;
  const startsAt = Date.parse(form.startsAt);
  const endsAt = Date.parse(form.endsAt);
  try {
    if (!form.name.trim()) throw new Error(t("pricingAdjustmentPage.validation.name"));
    if (!Number.isSafeInteger(startsAt) || startsAt < Date.now()) {
      throw new Error(t("pricingAdjustmentPage.validation.startsAt"));
    }
    if (!Number.isSafeInteger(endsAt) || endsAt <= startsAt) {
      throw new Error(t("pricingAdjustmentPage.validation.endsAt"));
    }
    saving.value = true;
    await createPricingAdjustment({
      model_id: props.modelId,
      name: form.name.trim(),
      description: form.description.trim() || null,
      factor_permille: parseFactorPermille(form.factor),
      starts_at: startsAt,
      ends_at: endsAt,
    });
    toastController.success(t("pricingAdjustmentPage.messages.created"));
    emit("created");
    isOpen.value = false;
  } catch (cause) {
    error.value = cause instanceof Error ? cause.message : String(cause);
  } finally {
    saving.value = false;
  }
}

watch(() => props.open, (open) => {
  if (open) reset();
});
</script>

<template>
  <Drawer v-model:open="isOpen" :direction="isDesktop ? 'right' : 'bottom'" :handle-only="true">
    <DrawerContent
      data-vaul-no-drag
      class="select-text! flex max-h-[92dvh] flex-col p-0 outline-none md:ml-auto md:h-full md:max-h-none md:w-[30rem] md:rounded-none"
    >
      <DrawerHeader class="flex flex-row items-center justify-between gap-3 border-b border-gray-200/80 px-4 py-4 text-left sm:px-6">
        <DrawerTitle class="text-base font-semibold text-gray-900">{{ t("pricingAdjustmentPage.form.title") }}</DrawerTitle>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          class="h-8 w-8 shrink-0 text-gray-500 hover:text-gray-900"
          :aria-label="t('common.close')"
          @click="isOpen = false"
        >
          <X class="h-4 w-4" />
        </Button>
      </DrawerHeader>
      <form class="flex min-h-0 flex-1 flex-col" @submit.prevent="submit">
        <div class="min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-5 sm:px-6">
          <div>
            <Label>{{ t("pricingAdjustmentPage.filters.model") }}</Label>
            <p class="mt-1.5 text-sm font-medium text-foreground">
              <span v-if="providerName" class="text-muted-foreground">{{ providerName }} · </span>{{ modelName }}
            </p>
          </div>
          <div>
            <Label for="model-adjustment-name">{{ t("pricingAdjustmentPage.form.name") }}</Label>
            <Input id="model-adjustment-name" v-model="form.name" class="mt-1.5" maxlength="120" />
          </div>
          <div>
            <Label for="model-adjustment-note">{{ t("pricingAdjustmentPage.form.note") }}</Label>
            <Input id="model-adjustment-note" v-model="form.description" class="mt-1.5" maxlength="1000" />
          </div>
          <div>
            <Label for="model-adjustment-factor">{{ t("pricingAdjustmentPage.form.factor") }}</Label>
            <Input id="model-adjustment-factor" v-model="form.factor" class="mt-1.5 font-mono" inputmode="decimal" />
          </div>
          <div class="grid gap-4 sm:grid-cols-2">
            <div>
              <Label for="model-adjustment-start">{{ t("pricingAdjustmentPage.form.startsAt") }}</Label>
              <Input id="model-adjustment-start" v-model="form.startsAt" type="datetime-local" step="60" class="mt-1.5" />
            </div>
            <div>
              <Label for="model-adjustment-end">{{ t("pricingAdjustmentPage.form.endsAt") }}</Label>
              <Input id="model-adjustment-end" v-model="form.endsAt" type="datetime-local" step="60" class="mt-1.5" />
            </div>
          </div>
          <dl v-if="timePreview" class="space-y-2 border-y border-border py-3 text-xs">
            <div><dt class="text-muted-foreground">{{ browserTimezone }}</dt><dd class="mt-1 font-mono">{{ timePreview.local }}</dd></div>
            <div><dt class="text-muted-foreground">UTC</dt><dd class="mt-1 font-mono">{{ timePreview.utc }}</dd></div>
          </dl>
          <p v-if="error" role="alert" class="border border-destructive/20 bg-destructive/5 p-3 text-sm text-destructive">{{ error }}</p>
        </div>
        <DrawerFooter class="border-t border-border px-4 py-4 sm:flex-row sm:justify-end sm:px-6">
          <Button type="button" variant="ghost" :disabled="saving" @click="isOpen = false">{{ t("common.cancel") }}</Button>
          <Button type="submit" :disabled="saving">
            <Loader2 v-if="saving" class="h-4 w-4 animate-spin" />
            {{ t("pricingAdjustmentPage.actions.create") }}
          </Button>
        </DrawerFooter>
      </form>
    </DrawerContent>
  </Drawer>
</template>
