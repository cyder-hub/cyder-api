<script setup lang="ts">
import { computed } from "vue";
import { Badge } from "@/components/ui/badge";
import { useAppI18n } from "@/i18n";
import type { SelfBilling } from "@/services/types/selfRecords";
import { formatPicoAmountString } from "@/utils/exactAmounts";
import { formatFactorPpm } from "@/pages/rate-card/composables/rateCardNumbers";
import SavedUsageTable from "@/pages/record/components/SavedUsageTable.vue";
const props = defineProps<{ billing: SelfBilling }>();
const { t } = useAppI18n();
const owners = computed(() => props.billing.tool
  ? [{ key: "primary" as const, value: props.billing, charge: props.billing.request_charge }, { key: "tool" as const, value: props.billing.tool, charge: null }]
  : [{ key: "primary" as const, value: props.billing, charge: props.billing.request_charge }]);
const price = (amount: string | null, currency: string | null) => currency ? formatPicoAmountString(amount, currency) : null;
</script>

<template>
  <section class="flex flex-col gap-5" data-self-billing>
    <section v-for="owner in owners" :key="owner.key" class="flex flex-col gap-3 border-b border-border pb-4">
      <div class="flex flex-wrap items-center justify-between gap-2"><h3 class="text-sm font-semibold">{{ t(`recordV22.owners.${owner.key}`) }}</h3><Badge v-if="owner.value.pricing" variant="outline">{{ t(`recordV22.status.${owner.value.pricing.status}`) }}</Badge><Badge v-if="owner.value.pricing" variant="outline">{{ t(`recordV22.status.${owner.value.pricing.wallet_settlement_status}`) }}</Badge></div>
      <dl v-if="owner.value.pricing" class="grid grid-cols-1 gap-3 text-xs sm:grid-cols-2">
        <div><dt class="text-muted-foreground">{{ t('selfWalletPricing.before') }}</dt><dd class="mt-1 break-all font-mono">{{ price(owner.value.pricing.subtotal_before_picos, owner.value.pricing.currency) ?? t('recordV22.unknownAmount') }}</dd></div>
        <div><dt class="text-muted-foreground">{{ t('selfWalletPricing.after') }}</dt><dd class="mt-1 break-all font-mono">{{ price(owner.value.pricing.subtotal_after_picos, owner.value.pricing.currency) ?? t('recordV22.unknownAmount') }}</dd></div>
        <div v-if="owner.value.pricing.adjustment_factor_ppm !== null"><dt class="text-muted-foreground">{{ t('selfWalletPricing.factor') }}</dt><dd class="mt-1 font-mono">{{ formatFactorPpm(owner.value.pricing.adjustment_factor_ppm) }}×</dd></div>
        <div><dt class="text-muted-foreground">{{ t('selfRecords.debit') }}</dt><dd class="mt-1 break-all font-mono">{{ price(owner.value.pricing.wallet_amount_picos, owner.value.pricing.wallet_currency) ?? t('recordV22.unknownAmount') }}</dd></div>
        <div v-if="owner.value.pricing.fx"><dt class="text-muted-foreground">{{ t('selfWalletPricing.fx') }}</dt><dd class="mt-1 break-all font-mono">{{ owner.value.pricing.fx.numerator }} / {{ owner.value.pricing.fx.denominator }}</dd></div>
      </dl>
      <SavedUsageTable :owner="owner.value" :request-charge="owner.charge" :currency="owner.value.pricing?.currency" :show-prices="owner.value.pricing !== null" />
      <ul v-if="owner.value.pricing?.issues.length" class="flex flex-col gap-1 text-xs text-muted-foreground"><li v-for="(issue, index) in owner.value.pricing.issues" :key="index">{{ t(`recordV22.issues.${issue.code}`) }}</li></ul>
    </section>
  </section>
</template>
