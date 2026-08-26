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
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { toastController } from "@/services/uiFeedback";
import type {
  AccountCurrency,
  CreditAdjustmentOperation,
  CreditAdjustmentPayload,
} from "@/services/types";
import {
  buildCreditAdjustmentPayload,
  CreditMoneyValidationError,
  newCreditOperationId,
} from "../composables/creditAccountState";
import CreditMoneyInput from "./CreditMoneyInput.vue";

const props = defineProps<{
  open: boolean;
  currency: AccountCurrency;
  busy: boolean;
  intentResetToken: number;
}>();
const emit = defineEmits<{
  (event: "update:open", value: boolean): void;
  (event: "submit", payload: CreditAdjustmentPayload): void;
}>();
const { t } = useI18n();

const form = reactive({
  operationId: "",
  operation: "ADD" as CreditAdjustmentOperation,
  amount: "",
  reason: "",
});
let submittedFingerprint: string | null = null;

watch(
  () => props.open,
  (open) => {
    if (!open) return;
    form.operationId = newCreditOperationId();
    form.operation = "ADD";
    form.amount = "";
    form.reason = "";
    submittedFingerprint = null;
  },
);

watch(
  () => props.intentResetToken,
  () => {
    if (!props.open) return;
    form.operationId = newCreditOperationId();
    submittedFingerprint = null;
  },
);

function messageFor(error: unknown): string {
  if (error instanceof CreditMoneyValidationError) {
    return t(`creditAccount.validation.${error.code}`);
  }
  if (error instanceof Error && error.message === "REASON_REQUIRED") {
    return t("creditAccount.validation.REASON_REQUIRED");
  }
  if (error instanceof Error && error.message === "REASON_TOO_LONG") {
    return t("creditAccount.validation.REASON_TOO_LONG");
  }
  return t("common.unknownError");
}

function submit() {
  try {
    let payload = buildCreditAdjustmentPayload(form);
    const fingerprint = JSON.stringify([
      payload.operation,
      payload.amount_micros,
      payload.reason,
    ]);
    if (submittedFingerprint !== null && submittedFingerprint !== fingerprint) {
      form.operationId = newCreditOperationId();
      payload = buildCreditAdjustmentPayload(form);
    }
    submittedFingerprint = fingerprint;
    emit("submit", payload);
  } catch (error: unknown) {
    toastController.error(messageFor(error));
  }
}
</script>

<template>
  <Dialog :open="open" @update:open="!busy && emit('update:open', $event)">
    <DialogContent class="sm:max-w-lg">
      <form @submit.prevent="submit">
        <DialogHeader>
          <DialogTitle>{{ t("creditAccount.adjust.title") }}</DialogTitle>
          <DialogDescription>
            {{ t("creditAccount.adjust.description") }}
          </DialogDescription>
        </DialogHeader>
        <div class="space-y-4 py-5">
          <div class="space-y-1.5">
            <Label>{{ t("creditAccount.adjust.operation") }}</Label>
            <Select
              :model-value="form.operation"
              :disabled="busy"
              @update:model-value="form.operation = $event as CreditAdjustmentOperation"
            >
              <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
              <SelectContent :body-lock="false">
                <SelectItem value="ADD">{{ t("creditAccount.adjust.operations.ADD") }}</SelectItem>
                <SelectItem value="DEDUCT">{{ t("creditAccount.adjust.operations.DEDUCT") }}</SelectItem>
                <SelectItem value="SET_TO">{{ t("creditAccount.adjust.operations.SET_TO") }}</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <CreditMoneyInput
            id="credit-adjustment-amount"
            v-model="form.amount"
            :label="t('creditAccount.adjust.amount')"
            :currency="currency"
            :disabled="busy"
            required
          />
          <p
            v-if="form.operation === 'SET_TO'"
            class="rounded-md border border-gray-200 bg-gray-50 px-3 py-2 text-xs leading-5 text-gray-600"
          >
            {{ t("creditAccount.adjust.setToZeroHint") }}
          </p>
          <div class="space-y-1.5">
            <Label for="credit-adjustment-reason">
              {{ t("creditAccount.adjust.reason") }}
              <span class="ml-0.5 text-red-500">*</span>
            </Label>
            <textarea
              id="credit-adjustment-reason"
              v-model="form.reason"
              rows="3"
              maxlength="500"
              :disabled="busy"
              class="flex min-h-24 w-full rounded-md border border-gray-200 bg-white px-3 py-2 text-sm text-gray-900 outline-none transition placeholder:text-gray-400 focus:border-gray-400 disabled:opacity-50"
            />
          </div>
          <p class="break-all font-mono text-[11px] leading-5 text-gray-400">
            {{ t("creditAccount.adjust.operationId") }}: {{ form.operationId }}
          </p>
        </div>
        <DialogFooter>
          <Button type="button" variant="ghost" :disabled="busy" @click="emit('update:open', false)">
            {{ t("common.cancel") }}
          </Button>
          <Button type="submit" :disabled="busy">
            {{ busy ? t("common.saving") : t("creditAccount.adjust.submit") }}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
</template>
