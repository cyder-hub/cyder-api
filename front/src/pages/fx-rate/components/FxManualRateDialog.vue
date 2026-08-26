<script setup lang="ts">
import { reactive, watch } from "vue";
import { useI18n } from "vue-i18n";

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { toastController } from "@/services/uiFeedback";
import type { ManualFxRatePayload } from "@/services/types";
import {
  buildManualFxRatePayload,
  FxRateInputError,
  newFxOperationId,
} from "../composables/fxRateState";

const props = defineProps<{
  open: boolean;
  busy: boolean;
  intentResetToken: number;
}>();
const emit = defineEmits<{
  (event: "update:open", value: boolean): void;
  (event: "submit", payload: ManualFxRatePayload): void;
}>();
const { t } = useI18n();
const form = reactive({
  operationId: "",
  baseCurrency: "USD",
  quoteCurrency: "CNY",
  rate: "",
  reason: "",
});
let submittedFingerprint: string | null = null;

function resetIntent(clearForm: boolean) {
  form.operationId = newFxOperationId();
  submittedFingerprint = null;
  if (clearForm) {
    form.baseCurrency = "USD";
    form.quoteCurrency = "CNY";
    form.rate = "";
    form.reason = "";
  }
}

watch(
  () => props.open,
  (open) => {
    if (open) resetIntent(true);
  },
);
watch(
  () => props.intentResetToken,
  () => {
    if (props.open) resetIntent(false);
  },
);

function submit() {
  try {
    let payload = buildManualFxRatePayload(form);
    const fingerprint = JSON.stringify([
      payload.base_currency,
      payload.quote_currency,
      payload.rate_picos,
      payload.reason,
    ]);
    if (submittedFingerprint !== null && submittedFingerprint !== fingerprint) {
      form.operationId = newFxOperationId();
      payload = buildManualFxRatePayload(form);
    }
    submittedFingerprint = fingerprint;
    emit("submit", payload);
  } catch (error: unknown) {
    toastController.error(
      error instanceof FxRateInputError
        ? t(`fxRatePage.validation.${error.code}`)
        : t("common.unknownError"),
    );
  }
}
</script>

<template>
  <Dialog :open="open" @update:open="!busy && emit('update:open', $event)">
    <DialogContent class="sm:max-w-lg">
      <form @submit.prevent="submit">
        <DialogHeader>
          <DialogTitle>{{ t("fxRatePage.manual.title") }}</DialogTitle>
          <DialogDescription>{{ t("fxRatePage.manual.description") }}</DialogDescription>
        </DialogHeader>
        <div class="grid grid-cols-1 gap-4 py-5 sm:grid-cols-2">
          <div class="space-y-1.5">
            <Label for="fx-base-currency">{{ t("fxRatePage.manual.base") }}</Label>
            <Input id="fx-base-currency" v-model="form.baseCurrency" maxlength="3" autocomplete="off" class="uppercase" :disabled="busy" />
          </div>
          <div class="space-y-1.5">
            <Label for="fx-quote-currency">{{ t("fxRatePage.manual.quote") }}</Label>
            <Input id="fx-quote-currency" v-model="form.quoteCurrency" maxlength="3" autocomplete="off" class="uppercase" :disabled="busy" />
          </div>
          <div class="space-y-1.5 sm:col-span-2">
            <Label for="fx-rate">{{ t("fxRatePage.manual.rate") }}</Label>
            <Input id="fx-rate" v-model="form.rate" inputmode="decimal" autocomplete="off" class="font-mono" :disabled="busy" />
            <p class="text-xs leading-5 text-gray-500">{{ t("fxRatePage.manual.rateHelp", { base: form.baseCurrency.toUpperCase() || 'BASE', quote: form.quoteCurrency.toUpperCase() || 'QUOTE' }) }}</p>
          </div>
          <div class="space-y-1.5 sm:col-span-2">
            <Label for="fx-reason">{{ t("fxRatePage.manual.reason") }}</Label>
            <textarea id="fx-reason" v-model="form.reason" rows="3" maxlength="500" :disabled="busy" class="flex min-h-24 w-full rounded-md border border-gray-200 bg-white px-3 py-2 text-sm outline-none focus:border-gray-400 disabled:opacity-50" />
          </div>
          <p class="break-all font-mono text-[11px] leading-5 text-gray-400 sm:col-span-2">{{ t("fxRatePage.manual.operationId") }}: {{ form.operationId }}</p>
        </div>
        <DialogFooter>
          <Button type="button" variant="ghost" :disabled="busy" @click="emit('update:open', false)">{{ t("common.cancel") }}</Button>
          <Button type="submit" :disabled="busy">{{ busy ? t("common.saving") : t("fxRatePage.manual.submit") }}</Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
</template>
