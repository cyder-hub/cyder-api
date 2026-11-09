<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import HelpHint from "@/components/HelpHint.vue";
import type { SelfBilling, SelfRecordConsumption } from "@/services/types/selfRecords";
import { formatIntegerString, formatPicoAmountString } from "@/utils/exactAmounts";
import { formatFactorPermille } from "@/pages/rate-card/composables/rateCardNumbers";
import { personalBillingRows, walletPrice, hasPricingAdjustment } from "./billingPresentation";
import { recordDecimalText } from "./recordState";
const props = defineProps<{ billing: SelfBilling; consumption?: SelfRecordConsumption }>();
const { t, locale, te } = useI18n();
const owners = computed(() => [
  {key:"primary",title:null,value:props.billing,charge:props.billing.request_charge},
  ...props.billing.tools.map(tool=>({key:"tool-"+tool.tool_ordinal,title:tool.model_name??tool.tool_kind,value:tool,charge:null})),
].map(owner=>({...owner,rows:personalBillingRows(owner.value,owner.charge)})));
const unitPrice = (value: string | null) => value?.replace(/\.00$/, "") ?? "/";
const reasonLabel = (code: string) => te(`recordPage.diagnostics.enum.${code}`) ? t(`recordPage.diagnostics.enum.${code}`) : t('recordMoneyLabels.unknownReason');
</script>

<template>
  <section class="flex flex-col gap-6" data-self-billing>
    <div v-if="consumption" class="flex items-start justify-between gap-4">
      <h3 class="text-sm font-semibold">{{ t('selfRecords.usagePricing') }}</h3>
      <dl class="min-w-0 text-right"><dt class="text-xs text-muted-foreground">{{ t('selfRecords.debit') }}<span v-if="consumption.currency" class="ml-1">({{ consumption.currency }})</span></dt><dd class="mt-1 break-all text-xl font-semibold tabular-nums" data-self-record-amount>{{ recordDecimalText(consumption.amount) ?? '/' }}</dd></dl>
    </div>
    <template v-for="owner in owners" :key="owner.key">
      <section v-if="owner.rows.length || owner.value.pricing" class="flex min-w-0 flex-col gap-3" :data-self-billing-owner="owner.key">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div class="flex flex-wrap items-center gap-2">
            <h3 class="text-sm font-semibold">{{ t(owner.key==='primary'?'recordMoneyLabels.owners.primary':'recordMoneyLabels.owners.tool') }}<span v-if="owner.title" class="ml-2 font-normal text-muted-foreground">{{owner.title}}</span></h3>
            <template v-if="owner.value.pricing">
              <Badge v-if="['PARTIALLY_RATED', 'UNRATED', 'RATING_FAILED'].includes(owner.value.pricing.status)" variant="outline" data-self-pricing-status>{{ t(`recordMoneyLabels.status.${owner.value.pricing.status}`) }}</Badge>
              <Badge v-if="['PARTIALLY_SETTLED', 'UNSETTLED'].includes(owner.value.pricing.wallet_settlement_status)" variant="outline" data-self-settlement-status>{{ t(`recordMoneyLabels.status.${owner.value.pricing.wallet_settlement_status}`) }}</Badge>
              <HelpHint v-if="owner.value.pricing.issues.length" :label="t('recordMoneyLabels.priceIssues')" :content="owner.value.pricing.issues.map(issue => t(`recordMoneyLabels.issues.${issue.code}`)).join(' · ')" />
            </template>
          </div>
          <span v-if="billing.tools.length && owner.value.pricing" class="text-lg font-semibold tabular-nums" data-self-owner-amount>{{ recordDecimalText(formatPicoAmountString(owner.value.pricing.wallet_amount_picos)) ?? '/' }}</span>
        </div>
        <div v-if="hasPricingAdjustment(owner.value.pricing) && owner.value.pricing" class="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground" data-self-pricing-adjustment>
          <span>{{ t('selfWalletPricing.factor') }} ×{{ formatFactorPermille(owner.value.pricing.adjustment_factor_permille!) }}</span>
          <span class="tabular-nums">{{ walletPrice(owner.value.pricing.subtotal_before_picos, owner.value.pricing) ?? '/' }} → {{ recordDecimalText(formatPicoAmountString(owner.value.pricing.wallet_amount_picos)) ?? '/' }}</span>
        </div>
        <Table v-if="owner.rows.length" class="w-full text-xs">
          <TableHeader><TableRow><TableHead class="whitespace-normal">{{ t('recordUsageLabels.usageItem') }}</TableHead><TableHead class="whitespace-normal text-right">{{ t('recordMoneyLabels.quantity') }}</TableHead><TableHead class="whitespace-normal text-right">{{ t('priceSimulation.unit') }}</TableHead><TableHead class="whitespace-normal text-right">{{ t('priceSimulation.amount') }}</TableHead></TableRow></TableHeader>
          <TableBody>
            <TableRow v-for="row in owner.rows" :key="row.key" class="align-top" :data-self-billing-row="row.labelKey">
              <TableCell class="max-w-40 whitespace-normal">
                <div class="flex items-center gap-1">
                  <span>{{ t(`recordUsageLabels.usageName.${row.labelKey}`) }}</span>
                  <HelpHint v-if="row.image" :label="t('recordUsageLabels.usageItem')" :content="[t(`recordMoneyLabels.imageClasses.${row.image.result_class}`), t(row.image.downstream_materialized ? 'recordMoneyLabels.materialized' : 'recordMoneyLabels.notMaterialized'), row.image.spec?.resolution?.value].filter(Boolean).join(' · ')" />
                  <HelpHint v-if="row.detail || row.unknownReason || row.issues.length" :label="t('recordMoneyLabels.priceIssues')" :content="[row.detail ? t('recordMoneyLabels.detailUsage') : '', row.unknownReason ? reasonLabel(row.unknownReason) : '', ...row.issues.map(issue => t(`recordMoneyLabels.issues.${issue.code}`))].filter(Boolean).join(' · ')" />
                </div>
                <p v-if="row.image?.spec?.dimensions" class="mt-1 text-muted-foreground tabular-nums">{{ row.image.spec.dimensions.width }} × {{ row.image.spec.dimensions.height }}</p>
                <p v-if="row.image?.spec?.quality" class="mt-1 text-muted-foreground">{{ row.image.spec.quality.value }}</p>
              </TableCell>
              <TableCell class="text-right tabular-nums"><span>{{ formatIntegerString(row.quantity, locale) ?? '/' }}</span></TableCell>
              <TableCell class="text-right tabular-nums"><template v-if="row.price">{{ unitPrice(walletPrice(row.price.unit_amount_picos, owner.value.pricing)) }}<template v-if="walletPrice(row.price.unit_amount_picos, owner.value.pricing) !== null"> / {{ row.measure === 'TOKEN' ? 'M' : '1' }}</template></template><span v-else>/</span></TableCell>
              <TableCell class="text-right font-medium tabular-nums">{{ row.price ? walletPrice(row.price.amount_picos, owner.value.pricing) ?? '/' : '/' }}</TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </section>
    </template>
  </section>
</template>
