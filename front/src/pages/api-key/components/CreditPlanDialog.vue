<script setup lang="ts">
import { ref, watch } from "vue";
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
import { toastController } from "@/services/uiFeedback";
import type {
  AccountCurrency,
  CreditReplenishmentPlan,
  CreditReplenishmentPlanPayload,
} from "@/services/types";
import {
  buildCreditPlanUpdatePayload,
  CreditMoneyValidationError,
  emptyCreditPlanDraft,
  planDraftFromPlan,
} from "../composables/creditAccountState";
import CreditPlanFields from "./CreditPlanFields.vue";

const props = defineProps<{
  open: boolean;
  currency: AccountCurrency;
  timezone: string;
  plan: CreditReplenishmentPlan | null;
  expectedRevision: number;
  busy: boolean;
}>();
const emit = defineEmits<{
  (event: "update:open", value: boolean): void;
  (event: "submit", payload: CreditReplenishmentPlanPayload): void;
}>();
const { t } = useI18n();
const draft = ref(emptyCreditPlanDraft());

watch(
  () => props.open,
  (open) => {
    if (open) draft.value = planDraftFromPlan(props.plan);
  },
);

function submit() {
  try {
    emit(
      "submit",
      buildCreditPlanUpdatePayload(draft.value, props.expectedRevision),
    );
  } catch (error: unknown) {
    if (error instanceof CreditMoneyValidationError) {
      toastController.error(t(`creditAccount.validation.${error.code}`));
    } else if (error instanceof Error && error.message === "CAP_BELOW_GRANT") {
      toastController.error(t("creditAccount.validation.CAP_BELOW_GRANT"));
    } else {
      toastController.error(t("common.unknownError"));
    }
  }
}
</script>

<template>
  <Dialog :open="open" @update:open="!busy && emit('update:open', $event)">
    <DialogContent layer="nested" class="sm:max-w-xl">
      <form @submit.prevent="submit">
        <DialogHeader>
          <DialogTitle>{{ t("creditAccount.plan.dialogTitle") }}</DialogTitle>
          <DialogDescription>
            {{ t("creditAccount.plan.timezoneDescription", { timezone }) }}
          </DialogDescription>
        </DialogHeader>
        <div class="py-5">
          <CreditPlanFields
            v-model="draft"
            id-prefix="credit-plan"
            :currency="currency"
            :disabled="busy"
          />
        </div>
        <DialogFooter>
          <Button type="button" variant="ghost" :disabled="busy" @click="emit('update:open', false)">
            {{ t("common.cancel") }}
          </Button>
          <Button type="submit" :disabled="busy">
            {{ busy ? t("common.saving") : t("common.save") }}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
</template>
