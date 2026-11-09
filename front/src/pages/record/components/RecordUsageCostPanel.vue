<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import type { RequestRecordDetail } from "@/services/types";
import { formatFactorPermille } from "@/pages/rate-card/composables/rateCardNumbers";
import { requestFinancialPresentation, ownerFinancialPresentation } from "../composables/costPresentation";
import SavedUsageTable from "./SavedUsageTable.vue";
const props = defineProps<{ record: RequestRecordDetail }>();
const { t } = useI18n();
const money = computed(() => requestFinancialPresentation(props.record));
const owners = computed(() => {
  const r=props.record;
  const primary={key:"primary",title:r.physical_model_name,billing:r.billing,currency:r.primary_pricing_currency_code,
    status:r.primary_pricing_status,requestCharge:r.billing.request_charge,
    money:ownerFinancialPresentation({amount_picos:r.primary_amount_picos,wallet_amount_picos:r.primary_wallet_amount_picos,usd_amount_picos:r.primary_usd_amount_picos,pricing_currency_code:r.primary_pricing_currency_code,wallet_currency_code:r.wallet_currency_code,accounting_flags:r.accounting_flags})};
  return [primary,...r.tools.map(tool=>({key:"tool-"+tool.tool_ordinal,title:tool.model_name??tool.tool_kind,billing:tool.billing,
    currency:tool.pricing_currency_code,status:tool.pricing_status,requestCharge:tool.billing.request_charge,
    money:ownerFinancialPresentation({...tool,wallet_currency_code:r.wallet_currency_code})}))];
});
</script>

<template>
  <section class="flex flex-col gap-5" data-record-usage-cost>
    <dl class="grid grid-cols-1 gap-4 border-b border-border pb-4 sm:grid-cols-3">
      <div v-for="(value, key) in money" :key="key" :data-record-money="key">
        <dt class="text-xs text-muted-foreground">{{ t(`recordMoneyLabels.money.${key}`) }}</dt>
        <dd class="mt-1 break-all font-mono text-sm">{{ value.amount ?? t('recordMoneyLabels.unknownAmount') }}</dd>
        <dd v-if="value.usd" class="mt-1 font-mono text-xs text-muted-foreground">{{ value.usd }}</dd>
        <dd class="mt-1"><Badge variant="outline">{{ t(`recordMoneyLabels.status.${value.status}`) }}</Badge></dd>
      </div>
    </dl>
    <section v-for="owner in owners" :key="owner.key" class="min-w-0 flex flex-col gap-3 border-b border-border pb-4" :data-billing-owner="owner.key">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <h3 class="text-sm font-semibold">{{ t(owner.key === 'primary' ? 'recordMoneyLabels.owners.primary' : 'recordMoneyLabels.owners.tool') }}<span v-if="owner.title" class="ml-2 font-normal text-muted-foreground">{{ owner.title }}</span></h3>
        <div class="flex flex-wrap items-center gap-2"><Badge variant="outline">{{ t(`recordMoneyLabels.status.${owner.status}`) }}</Badge><Popover v-if="owner.billing.rate_card_version_id || owner.billing.pricing_adjustment_id || owner.billing.schedule"><PopoverTrigger as-child><Button variant="ghost" size="sm">{{ t('recordMoneyLabels.savedPriceEvidence') }}</Button></PopoverTrigger><PopoverContent class="flex flex-col gap-2 text-xs">
          <p v-if="owner.billing.rate_card_version_id">{{ t('recordMoneyLabels.rateVersion', { id: owner.billing.rate_card_version_id }) }}</p>
          <p v-if="owner.billing.pricing_adjustment_id">{{ t('recordMoneyLabels.adjustment', { id: owner.billing.pricing_adjustment_id }) }}</p>
          <p v-if="owner.billing.schedule">{{ t('recordMoneyLabels.scheduleVersion', { id: owner.billing.schedule.schedule_version_id }) }} · {{ t(owner.billing.schedule.matched ? 'common.yes' : 'common.no') }}</p>
        </PopoverContent></Popover></div>
      </div>
      <dl class="grid min-w-0 grid-cols-1 gap-3 text-xs sm:grid-cols-3" data-owner-money><div v-for="(value,key) in owner.money" :key="key"><dt class="text-muted-foreground">{{ t(`recordMoneyLabels.money.${key}`) }}</dt><dd class="mt-1 break-all tabular-nums">{{value.amount}}</dd><dd v-if="value.usd" class="mt-1 break-all text-muted-foreground tabular-nums">{{value.usd}}</dd></div></dl>
      <p v-if="owner.billing.adjustment_factor_permille!==undefined" class="text-xs text-muted-foreground">{{t('selfWalletPricing.factor')}} {{formatFactorPermille(owner.billing.adjustment_factor_permille)}}×</p>
      <SavedUsageTable :owner="owner.billing" :request-charge="owner.requestCharge" :currency="owner.currency" />
      <ul v-if="owner.billing.issues?.length" class="flex flex-col gap-1 text-xs text-muted-foreground"><li v-for="(issue, index) in owner.billing.issues" :key="index">{{ t(`recordMoneyLabels.issues.${issue.code}`) }}</li></ul>
    </section>
    <template v-for="fx in record.billing.fx" :key="fx.fx_rate_fact_id"><p v-for="(issue, index) in fx.issues" :key="index" class="text-sm text-destructive">{{ t('recordMoneyLabels.fxOverflow', { use: t(`recordMoneyLabels.fxUses.${issue.use}`) }) }}</p></template>
    <p class="text-xs text-muted-foreground">{{ t('recordMoneyLabels.savedOnly') }}</p>
  </section>
</template>
