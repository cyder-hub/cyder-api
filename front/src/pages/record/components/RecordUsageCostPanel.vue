<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import type { RequestRecordDetail, PricingStatus } from "@/services/types";
import { formatPicoAmountString } from "@/utils/exactAmounts";
import { formatFactorPpm } from "@/pages/rate-card/composables/rateCardNumbers";
import { requestFinancialPresentation, requestUsdShares } from "../composables/costPresentation";
import { savedOwnerSubtotals } from "../composables/recordUsageCost";
import SavedUsageTable from "./SavedUsageTable.vue";
const props = defineProps<{ record: RequestRecordDetail }>();
const { t } = useI18n();
const money = computed(() => requestFinancialPresentation(props.record));
const owners = computed(() => {
  const record = props.record;
  const primary = { key: "primary", billing: record.billing, currency: record.pricing_currency_code,
    status: record.primary_pricing_status ?? record.pricing_status, saved: record.pricing, requestCharge: record.billing.request_charge };
  const values = record.billing.tool ? [primary, { key: "tool", billing: record.billing.tool, currency: record.billing.tool.source_currency_code ?? null,
    status: record.tool_pricing_status!, saved: record.tool_pricing, requestCharge: undefined }] : [primary];
  return values.map(owner => {
    const amounts = savedOwnerSubtotals(owner.billing, owner.status as PricingStatus, owner.requestCharge);
    return { ...owner, amounts, consistent: !!owner.saved && owner.saved.subtotal_before_picos === amounts.subtotal_before_picos && owner.saved.subtotal_after_picos === amounts.subtotal_after_picos };
  });
});
const usdShares = computed(() => ({ valuation: requestUsdShares(props.record, "VALUATION"), cost: requestUsdShares(props.record, "COST"), wallet: requestUsdShares(props.record, "WALLET_DEBIT") }));
const price = (amount: string | null | undefined, currency: string | null) => currency ? formatPicoAmountString(amount, currency) : null;
</script>

<template>
  <section class="flex flex-col gap-5" data-record-usage-cost>
    <dl class="grid grid-cols-1 gap-4 border-b border-border pb-4 sm:grid-cols-3">
      <div v-for="(value, key) in money" :key="key" :data-record-money="key">
        <dt class="text-xs text-muted-foreground">{{ t(`recordV22.money.${key}`) }}</dt>
        <dd class="mt-1 break-all font-mono text-sm">{{ value.amount ?? t('recordV22.unknownAmount') }}</dd>
        <dd v-if="value.usd" class="mt-1 font-mono text-xs text-muted-foreground">{{ value.usd }}</dd>
        <dd class="mt-1"><Badge variant="outline">{{ t(`recordV22.status.${value.status}`) }}</Badge></dd>
      </div>
    </dl>
    <section v-for="owner in owners" :key="owner.key" class="min-w-0 flex flex-col gap-3 border-b border-border pb-4" :data-billing-owner="owner.key">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <h3 class="text-sm font-semibold">{{ t(`recordV22.owners.${owner.key}`) }}</h3>
        <div class="flex flex-wrap items-center gap-2"><Badge variant="outline">{{ t(`recordV22.status.${owner.status}`) }}</Badge><Popover v-if="owner.billing.rate_card_version_id || owner.billing.pricing_adjustment_id || owner.billing.schedule"><PopoverTrigger as-child><Button variant="ghost" size="sm">{{ t('recordV22.savedPriceEvidence') }}</Button></PopoverTrigger><PopoverContent class="flex flex-col gap-2 text-xs">
          <p v-if="owner.billing.rate_card_version_id">{{ t('recordV22.rateVersion', { id: owner.billing.rate_card_version_id }) }}</p>
          <p v-if="owner.billing.pricing_adjustment_id">{{ t('recordV22.adjustment', { id: owner.billing.pricing_adjustment_id }) }}</p>
          <p v-if="owner.billing.schedule">{{ t('recordV22.scheduleVersion', { id: owner.billing.schedule.schedule_version_id }) }} · {{ t(owner.billing.schedule.matched ? 'common.yes' : 'common.no') }}</p>
        </PopoverContent></Popover></div>
      </div>
      <p v-if="!owner.consistent" role="alert" class="text-sm text-destructive">{{ t('recordV22.inconsistentEvidence') }}</p>
      <dl v-else class="grid grid-cols-1 gap-3 text-xs sm:grid-cols-3">
        <div><dt class="text-muted-foreground">{{ t('selfWalletPricing.before') }}</dt><dd class="mt-1 break-all font-mono">{{ price(owner.amounts.subtotal_before_picos, owner.currency) ?? t('recordV22.unknownAmount') }}</dd></div>
        <div v-if="owner.billing.adjustment_factor_ppm !== undefined"><dt class="text-muted-foreground">{{ t('selfWalletPricing.factor') }}</dt><dd class="mt-1 font-mono">{{ formatFactorPpm(owner.billing.adjustment_factor_ppm) }}×</dd></div>
        <div><dt class="text-muted-foreground">{{ t('selfWalletPricing.after') }}</dt><dd class="mt-1 break-all font-mono">{{ price(owner.amounts.subtotal_after_picos, owner.currency) ?? t('recordV22.unknownAmount') }}</dd></div>
      </dl>
      <dl v-if="record.billing.tool" class="grid grid-cols-1 gap-3 text-xs sm:grid-cols-3" data-owner-usd-shares><div v-for="(shares, key) in usdShares" :key="key"><dt class="text-muted-foreground">{{ t(`recordV22.money.${key}`) }} (USD)</dt><dd class="mt-1 break-all font-mono">{{ formatPicoAmountString(owner.key === 'primary' ? shares.primary : shares.tool, 'USD') ?? t('recordV22.unknownAmount') }}</dd></div></dl>
      <SavedUsageTable :owner="owner.billing" :request-charge="owner.requestCharge" :currency="owner.currency" />
      <ul v-if="owner.billing.issues?.length" class="flex flex-col gap-1 text-xs text-muted-foreground"><li v-for="(issue, index) in owner.billing.issues" :key="index">{{ t(`recordV22.issues.${issue.code}`) }}</li></ul>
    </section>
    <template v-for="fx in record.billing.fx" :key="fx.fx_rate_fact_id"><p v-for="(issue, index) in fx.issues" :key="index" class="text-sm text-destructive">{{ t('recordV22.fxOverflow', { use: t(`recordV22.fxUses.${issue.use}`) }) }}</p></template>
    <p class="text-xs text-muted-foreground">{{ t('recordV22.savedOnly') }}</p>
  </section>
</template>
