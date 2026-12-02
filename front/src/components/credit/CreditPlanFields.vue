<script setup lang="ts">
import { useI18n } from "vue-i18n";

import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type {
  AccountCurrency,
  CreditReplenishmentInterval,
  CreditReplenishmentMode,
} from "@/services/types";
import type { CreditPlanDraft } from "@/composables/creditAccountState";
import CreditMoneyInput from "./CreditMoneyInput.vue";

defineProps<{
  currency: AccountCurrency;
  disabled?: boolean;
  idPrefix: string;
}>();

const draft = defineModel<CreditPlanDraft>({ required: true });
const { t } = useI18n();
</script>

<template>
  <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
    <div class="space-y-1.5">
      <Label :for="`${idPrefix}-mode`" class="text-gray-700">{{ t("creditAccount.plan.mode") }}</Label>
      <Select
        :model-value="draft.mode"
        :disabled="disabled"
        @update:model-value="draft.mode = $event as CreditReplenishmentMode"
      >
        <SelectTrigger :id="`${idPrefix}-mode`" class="w-full"><SelectValue /></SelectTrigger>
        <SelectContent :body-lock="false">
          <SelectGroup>
          <SelectItem value="FIXED_GRANT">{{ t("creditAccount.plan.modes.FIXED_GRANT") }}</SelectItem>
          <SelectItem value="TOP_UP_TO">{{ t("creditAccount.plan.modes.TOP_UP_TO") }}</SelectItem>
          </SelectGroup>
        </SelectContent>
      </Select>
    </div>
    <div class="space-y-1.5">
      <Label :for="`${idPrefix}-interval`" class="text-gray-700">{{ t("creditAccount.plan.interval") }}</Label>
      <Select
        :model-value="draft.interval"
        :disabled="disabled"
        @update:model-value="draft.interval = $event as CreditReplenishmentInterval"
      >
        <SelectTrigger :id="`${idPrefix}-interval`" class="w-full"><SelectValue /></SelectTrigger>
        <SelectContent :body-lock="false">
          <SelectGroup>
          <SelectItem value="DAILY">{{ t("creditAccount.plan.intervals.DAILY") }}</SelectItem>
          <SelectItem value="WEEKLY">{{ t("creditAccount.plan.intervals.WEEKLY") }}</SelectItem>
          <SelectItem value="MONTHLY">{{ t("creditAccount.plan.intervals.MONTHLY") }}</SelectItem>
          </SelectGroup>
        </SelectContent>
      </Select>
    </div>

    <template v-if="draft.mode === 'FIXED_GRANT'">
      <CreditMoneyInput
        :id="`${idPrefix}-grant`"
        v-model="draft.grantAmount"
        :label="t('creditAccount.plan.grantAmount')"
        :currency="currency"
        :disabled="disabled"
        required
      />
      <CreditMoneyInput
        :id="`${idPrefix}-cap`"
        v-model="draft.capAmount"
        :label="t('creditAccount.plan.capAmount')"
        :currency="currency"
        :disabled="disabled"
        :placeholder="t('creditAccount.plan.noCap')"
        :help="t('creditAccount.plan.capHelp')"
      />
    </template>
    <CreditMoneyInput
      v-else
      :id="`${idPrefix}-target`"
      v-model="draft.targetAmount"
      :label="t('creditAccount.plan.targetAmount')"
      :currency="currency"
      :disabled="disabled"
      class="sm:col-span-2"
      required
    />
  </div>
</template>
