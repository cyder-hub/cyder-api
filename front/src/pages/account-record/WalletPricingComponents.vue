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
  { key: "primary", title: null, value: props.billing, charge: props.billing.request_charge },
  ...props.billing.tools.map((tool) => ({
    key: "tool-" + tool.tool_ordinal,
    title: tool.model_name ?? tool.tool_kind,
    value: tool,
    charge: null,
  })),
].map((owner) => ({ ...owner, rows: personalBillingRows(owner.value, owner.charge) })));

const unitPrice = (value: string | null) => value?.replace(/\.00$/, "") ?? "/";
const reasonLabel = (code: string) =>
  te(`recordPage.diagnostics.enum.${code}`)
    ? t(`recordPage.diagnostics.enum.${code}`)
    : t("recordMoneyLabels.unknownReason");
</script>

<template>
  <section class="flex flex-col gap-4" data-self-billing>
    <div v-if="consumption" class="flex items-end justify-between gap-4 border-b border-gray-100 pb-3">
      <h3 class="text-sm font-semibold text-gray-900">{{ t("selfRecords.usagePricing") }}</h3>
      <dl class="min-w-0 text-right">
        <dt class="text-[11px] font-medium text-gray-400">
          {{ t("selfRecords.debit") }}<span v-if="consumption.currency" class="ml-1">({{ consumption.currency }})</span>
        </dt>
        <dd class="mt-0.5 break-all text-lg font-semibold tracking-tight text-gray-900 tabular-nums" data-self-record-amount>
          {{ recordDecimalText(consumption.amount) ?? "/" }}
        </dd>
      </dl>
    </div>

    <template v-for="owner in owners" :key="owner.key">
      <section
        v-if="owner.rows.length || owner.value.pricing"
        class="flex min-w-0 flex-col overflow-hidden rounded-lg border border-gray-200/80 bg-white"
        :data-self-billing-owner="owner.key"
      >
        <div class="flex flex-wrap items-center justify-between gap-2 border-b border-gray-100 bg-gray-50/70 px-3.5 py-2">
          <div class="flex flex-wrap items-center gap-2">
            <h4 class="text-xs font-semibold text-gray-700">
              {{ t(owner.key === "primary" ? "recordMoneyLabels.owners.primary" : "recordMoneyLabels.owners.tool") }}
              <span v-if="owner.title" class="ml-1.5 font-mono font-normal text-gray-500">{{ owner.title }}</span>
            </h4>
            <template v-if="owner.value.pricing">
              <Badge
                v-if="['PARTIALLY_RATED', 'UNRATED', 'RATING_FAILED'].includes(owner.value.pricing.status)"
                variant="secondary"
                class="rounded-full border-0 bg-amber-50 px-2 py-0 text-[11px] leading-5 font-medium text-amber-700"
                data-self-pricing-status
              >
                {{ t(`recordMoneyLabels.status.${owner.value.pricing.status}`) }}
              </Badge>
              <Badge
                v-if="['PARTIALLY_SETTLED', 'UNSETTLED'].includes(owner.value.pricing.wallet_settlement_status)"
                variant="secondary"
                class="rounded-full border-0 bg-amber-50 px-2 py-0 text-[11px] leading-5 font-medium text-amber-700"
                data-self-settlement-status
              >
                {{ t(`recordMoneyLabels.status.${owner.value.pricing.wallet_settlement_status}`) }}
              </Badge>
              <HelpHint
                v-if="owner.value.pricing.issues.length"
                :label="t('recordMoneyLabels.priceIssues')"
                :content="owner.value.pricing.issues.map(issue => t(`recordMoneyLabels.issues.${issue.code}`)).join(' · ')"
              />
            </template>
          </div>

          <div class="flex items-center gap-3">
            <div
              v-if="hasPricingAdjustment(owner.value.pricing) && owner.value.pricing"
              class="inline-flex flex-wrap items-center gap-1.5 rounded-md bg-white px-2 py-0.5 text-[11px] text-gray-500 ring-1 ring-inset ring-gray-200/80"
              data-self-pricing-adjustment
            >
              <span class="font-medium text-gray-700">
                {{ t("selfWalletPricing.factor") }} ×{{ formatFactorPermille(owner.value.pricing.adjustment_factor_permille!) }}
              </span>
              <span class="text-gray-300" aria-hidden="true">·</span>
              <span class="tabular-nums">
                {{ walletPrice(owner.value.pricing.subtotal_before_picos, owner.value.pricing) ?? "/" }} →
                {{ recordDecimalText(formatPicoAmountString(owner.value.pricing.wallet_amount_picos)) ?? "/" }}
              </span>
            </div>
            <span
              v-if="billing.tools.length && owner.value.pricing"
              class="text-sm font-semibold text-gray-900 tabular-nums"
              data-self-owner-amount
            >
              {{ recordDecimalText(formatPicoAmountString(owner.value.pricing.wallet_amount_picos)) ?? "/" }}
            </span>
          </div>
        </div>

        <Table v-if="owner.rows.length" class="w-full text-xs">
          <TableHeader>
            <TableRow class="bg-gray-50/40 hover:bg-gray-50/40">
              <TableHead class="h-8 whitespace-normal px-3.5 text-[11px] font-medium text-gray-500">
                {{ t("recordUsageLabels.usageItem") }}
              </TableHead>
              <TableHead class="h-8 whitespace-normal px-3 text-right text-[11px] font-medium text-gray-500">
                {{ t("recordMoneyLabels.quantity") }}
              </TableHead>
              <TableHead class="h-8 whitespace-normal px-3 text-right text-[11px] font-medium text-gray-500">
                {{ t("priceSimulation.unit") }}
              </TableHead>
              <TableHead class="h-8 whitespace-normal px-3.5 text-right text-[11px] font-medium text-gray-500">
                {{ t("priceSimulation.amount") }}
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow
              v-for="row in owner.rows"
              :key="row.key"
              class="align-top transition-colors hover:bg-gray-50/50"
              :data-self-billing-row="row.labelKey"
            >
              <TableCell class="max-w-48 whitespace-normal px-3.5 py-2.5 text-gray-700">
                <div class="flex items-center gap-1">
                  <span>{{ t(`recordUsageLabels.usageName.${row.labelKey}`) }}</span>
                  <HelpHint
                    v-if="row.image"
                    :label="t('recordUsageLabels.usageItem')"
                    :content="[
                      t(`recordMoneyLabels.imageClasses.${row.image.result_class}`),
                      t(row.image.downstream_materialized ? 'recordMoneyLabels.materialized' : 'recordMoneyLabels.notMaterialized'),
                      row.image.spec?.resolution?.value,
                    ].filter(Boolean).join(' · ')"
                  />
                  <HelpHint
                    v-if="row.detail || row.unknownReason || row.issues.length"
                    :label="t('recordMoneyLabels.priceIssues')"
                    :content="[
                      row.detail ? t('recordMoneyLabels.detailUsage') : '',
                      row.unknownReason ? reasonLabel(row.unknownReason) : '',
                      ...row.issues.map(issue => t(`recordMoneyLabels.issues.${issue.code}`)),
                    ].filter(Boolean).join(' · ')"
                  />
                </div>
                <p v-if="row.image?.spec?.dimensions" class="mt-0.5 text-[11px] text-gray-400 tabular-nums">
                  {{ row.image.spec.dimensions.width }} × {{ row.image.spec.dimensions.height }}
                </p>
                <p v-if="row.image?.spec?.quality" class="mt-0.5 text-[11px] text-gray-400">
                  {{ row.image.spec.quality.value }}
                </p>
              </TableCell>
              <TableCell class="px-3 py-2.5 text-right text-gray-700 tabular-nums">
                <span>{{ formatIntegerString(row.quantity, locale) ?? "/" }}</span>
              </TableCell>
              <TableCell class="px-3 py-2.5 text-right text-gray-500 tabular-nums">
                <template v-if="row.price">
                  {{ unitPrice(walletPrice(row.price.unit_amount_picos, owner.value.pricing)) }}
                  <template v-if="walletPrice(row.price.unit_amount_picos, owner.value.pricing) !== null">
                    / {{ row.measure === "TOKEN" ? "M" : "1" }}
                  </template>
                </template>
                <span v-else>/</span>
              </TableCell>
              <TableCell class="px-3.5 py-2.5 text-right font-medium text-gray-900 tabular-nums">
                {{ row.price ? walletPrice(row.price.amount_picos, owner.value.pricing) ?? "/" : "/" }}
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </section>
    </template>
  </section>
</template>
